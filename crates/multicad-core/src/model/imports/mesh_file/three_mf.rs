use super::{MAX_MESH_TRIANGLES, MAX_MESH_VERTICES, MeshGeometry, MeshUnit};
use quick_xml::{
    NsReader, XmlVersion,
    events::{BytesStart, Event},
    name::{NamespaceResolver, ResolveResult},
};
use std::{
    collections::BTreeMap,
    io::{Cursor, Read},
    sync::Arc,
};
use zip::ZipArchive;

const MAX_ENTRIES: usize = 8192;
const MAX_XML_BYTES: usize = 96 * 1024 * 1024;
const MAX_REFERENCES: usize = 16_384;
const MAX_DEPTH: usize = 64;
const START_PART: &str = "http://schemas.microsoft.com/3dmanufacturing/2013/01/3dmodel";
const RELATIONSHIPS: &[u8] = b"http://schemas.openxmlformats.org/package/2006/relationships";
const CORE: &[u8] = b"http://schemas.microsoft.com/3dmanufacturing/core/2015/02";
const PRODUCTION: &str = "http://schemas.microsoft.com/3dmanufacturing/production/2015/06";
const MATERIAL: &str = "http://schemas.microsoft.com/3dmanufacturing/material/2015/02";

type Archive<'a> = ZipArchive<Cursor<&'a [u8]>>;

pub(super) fn read(bytes: &[u8]) -> Result<(MeshGeometry, MeshUnit), String> {
    let mut archive = ZipArchive::new(Cursor::new(bytes)).map_err(|error| error.to_string())?;
    if archive.len() > MAX_ENTRIES {
        return Err("The 3MF package has too many entries".into());
    }
    let mut remaining = MAX_XML_BYTES;
    let root = root_part(&part_bytes(&mut archive, "_rels/.rels", &mut remaining)?)?;
    let mut state = Package {
        archive,
        root: root.clone(),
        remaining,
        files: BTreeMap::new(),
        refs: 0,
    };
    let model = state.model(&root)?;
    let mut mesh = MeshGeometry::default();
    for item in &model.build {
        state.place(item, &root, Affine::IDENTITY, &mut vec![], &mut mesh)?;
    }
    Ok((mesh, model.unit))
}

fn part_bytes(
    archive: &mut Archive<'_>,
    path: &str,
    remaining: &mut usize,
) -> Result<Vec<u8>, String> {
    let member = archive
        .by_name(path)
        .map_err(|error| format!("3MF part {path}: {error}"))?;
    if member.is_dir() || member.size() > *remaining as u64 {
        return Err("The 3MF model parts exceed the XML budget".into());
    }
    let mut bytes = vec![];
    member
        .take(*remaining as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    *remaining = remaining
        .checked_sub(bytes.len())
        .ok_or("The 3MF model parts exceed the XML budget")?;
    Ok(bytes)
}

fn part_path(target: &str) -> Result<String, String> {
    let path = target.strip_prefix('/').unwrap_or(target);
    if path.contains(['\\', ':', '?', '#'])
        || path.split('/').any(|part| matches!(part, "" | "." | ".."))
    {
        return Err("Invalid internal 3MF model path".into());
    }
    Ok(path.to_owned())
}

fn root_part(xml: &[u8]) -> Result<String, String> {
    let mut reader = NsReader::from_reader(xml);
    let mut root = None;
    let mut depth = 0;
    let mut seen = false;
    loop {
        let event = reader.read_event().map_err(|error| error.to_string())?;
        let element = match event {
            Event::Start(ref element) | Event::Empty(ref element) => element,
            Event::End(_) => {
                depth -= 1;
                continue;
            }
            Event::DocType(_) => return Err("3MF XML document types are unsupported".into()),
            Event::Eof if depth == 0 => {
                return root.ok_or_else(|| "The 3MF package has no root model relationship".into());
            }
            Event::Eof => return Err("The 3MF relationships XML is incomplete".into()),
            _ => continue,
        };
        let local = element.local_name();
        let name = match reader.resolver().resolve_element(element.name()).0 {
            ResolveResult::Bound(namespace) if namespace.0 == RELATIONSHIPS => local.as_ref(),
            _ => b"",
        };
        match (depth, name) {
            (0, b"Relationships") if !seen => seen = true,
            (0, _) => return Err("The 3MF package needs a Relationships root".into()),
            (1, b"Relationship") => {
                let attrs = attributes(element)?;
                if attrs.get("Type").is_some_and(|kind| kind == START_PART) {
                    if root.is_some()
                        || attrs
                            .get("TargetMode")
                            .is_some_and(|mode| mode != "Internal")
                    {
                        return Err("3MF requires one internal root model relationship".into());
                    }
                    root = Some(part_path(required(&attrs, "Target")?)?);
                }
            }
            _ => {}
        }
        if matches!(event, Event::Start(_)) {
            depth += 1;
            if depth > MAX_DEPTH {
                return Err("The 3MF relationships XML is nested too deeply".into());
            }
        }
    }
}

#[derive(Clone, Copy)]
struct Affine([f64; 12]);

impl Affine {
    const IDENTITY: Self = Self([1., 0., 0., 0., 1., 0., 0., 0., 1., 0., 0., 0.]);

    fn parse(value: Option<&String>, unit: MeshUnit) -> Result<Self, String> {
        let Some(value) = value else {
            return Ok(Self::IDENTITY);
        };
        let mut words = value.split_ascii_whitespace();
        let mut matrix = [0.; 12];
        for coefficient in &mut matrix {
            *coefficient = number(words.next().ok_or("A 3MF transform needs 12 values")?)?;
        }
        if words.next().is_some() {
            return Err("A 3MF transform needs 12 values".into());
        }
        for translation in &mut matrix[9..] {
            *translation *= unit.to_mm();
        }
        let result = Self(matrix);
        let determinant = result.determinant();
        if !determinant.is_finite() || determinant == 0. {
            return Err("A 3MF object transform is singular or non-finite".into());
        }
        Ok(result)
    }

    fn point(self, point: [f64; 3]) -> [f64; 3] {
        let m = self.0;
        std::array::from_fn(|j| {
            point[0] * m[j] + point[1] * m[3 + j] + point[2] * m[6 + j] + m[9 + j]
        })
    }

    fn then(self, outer: Self) -> Self {
        let a = self.0;
        let b = outer.0;
        let mut out = [0.; 12];
        for i in 0..3 {
            for j in 0..3 {
                out[i * 3 + j] =
                    a[i * 3] * b[j] + a[i * 3 + 1] * b[3 + j] + a[i * 3 + 2] * b[6 + j];
            }
        }
        out[9..].copy_from_slice(&outer.point([a[9], a[10], a[11]]));
        Self(out)
    }

    fn determinant(self) -> f64 {
        let [a, b, c, d, e, f, g, h, i, ..] = self.0;
        a * (e * i - f * h) - b * (d * i - f * g) + c * (d * h - e * g)
    }
}

struct Item {
    object: u32,
    path: Option<String>,
    transform: Affine,
}

#[derive(Default)]
struct Object {
    mesh: MeshGeometry,
    parts: Vec<Item>,
}

#[derive(Default)]
struct Model {
    unit: MeshUnit,
    objects: BTreeMap<u32, Object>,
    build: Vec<Item>,
}

struct Package<'a> {
    archive: Archive<'a>,
    root: String,
    remaining: usize,
    files: BTreeMap<String, Arc<Model>>,
    refs: usize,
}

impl Package<'_> {
    fn model(&mut self, path: &str) -> Result<Arc<Model>, String> {
        if let Some(model) = self.files.get(path) {
            return Ok(Arc::clone(model));
        }
        let model = Arc::new(parse_model(&part_bytes(
            &mut self.archive,
            path,
            &mut self.remaining,
        )?)?);
        self.files.insert(path.to_owned(), Arc::clone(&model));
        Ok(model)
    }

    fn place(
        &mut self,
        item: &Item,
        document: &str,
        outer: Affine,
        active: &mut Vec<(String, u32)>,
        mesh: &mut MeshGeometry,
    ) -> Result<(), String> {
        self.refs += 1;
        let path = item.path.as_deref().unwrap_or(document);
        let key = (path.to_owned(), item.object);
        if self.refs > MAX_REFERENCES || active.len() >= MAX_DEPTH || active.contains(&key) {
            return Err(
                "The 3MF build contains circular or too many nested component references".into(),
            );
        }
        let model = self.model(path)?;
        let object = model
            .objects
            .get(&item.object)
            .ok_or_else(|| format!("3MF object {} is missing in {path}", item.object))?;
        let transform = item.transform.then(outer);
        active.push(key);
        if object.parts.is_empty() {
            append_mesh(mesh, &object.mesh, transform)?;
        } else {
            for child in &object.parts {
                if path != self.root && child.path.is_some() {
                    return Err(
                        "Only the root 3MF model can reference components in other model parts"
                            .into(),
                    );
                }
                self.place(child, path, transform, active, mesh)?;
            }
        }
        active.pop();
        Ok(())
    }
}

fn append_mesh(
    output: &mut MeshGeometry,
    source: &MeshGeometry,
    transform: Affine,
) -> Result<(), String> {
    if source.triangles.is_empty() {
        return Err("A 3MF build object contains no mesh triangles".into());
    }
    if output.triangles.len() + source.triangles.len() > MAX_MESH_TRIANGLES {
        return Err("The placed 3MF build exceeds the triangle budget".into());
    }
    let mut mapped = vec![None; source.vertices.len()];
    let determinant = transform.determinant();
    if !determinant.is_finite() || determinant == 0. {
        return Err("A composed 3MF transform is singular or non-finite".into());
    }
    for indices in &source.triangles {
        let mut triangle = [0; 3];
        for (next, &index) in triangle.iter_mut().zip(indices) {
            let slot = mapped
                .get_mut(index as usize)
                .ok_or("A 3MF triangle refers to a missing vertex")?;
            if slot.is_none() {
                if output.vertices.len() >= MAX_MESH_VERTICES {
                    return Err("The placed 3MF build exceeds the vertex budget".into());
                }
                *slot = Some(output.vertices.len() as u32);
                output
                    .vertices
                    .push(transform.point(source.vertices[index as usize]));
            }
            *next = slot.expect("stored vertex index");
        }
        if determinant < 0. {
            triangle.swap(1, 2);
        }
        output.triangles.push(triangle);
    }
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tag {
    Model,
    Resources,
    Object,
    Mesh,
    Vertices,
    Triangles,
    Components,
    Build,
    Other,
}

fn parse_model(xml: &[u8]) -> Result<Model, String> {
    let mut model = Model::default();
    let mut active_object = None;
    let mut parents = Vec::new();
    let mut reader = NsReader::from_reader(xml);
    let mut root_seen = false;
    loop {
        let event = reader.read_event().map_err(|error| error.to_string())?;
        let (element, container) = match event {
            Event::Start(ref element) => (element, true),
            Event::Empty(ref element) => (element, false),
            Event::End(_) => {
                parents.pop();
                continue;
            }
            Event::DocType(_) => return Err("3MF XML document types are unsupported".into()),
            Event::Eof if root_seen && parents.is_empty() => break,
            Event::Eof => return Err("The 3MF model XML is incomplete".into()),
            _ => continue,
        };
        let local = element.local_name();
        let name = match reader.resolver().resolve_element(element.name()).0 {
            ResolveResult::Bound(namespace) if namespace.0 == CORE => local.as_ref(),
            _ => b"",
        };
        let tag = match (parents.as_slice(), name) {
            ([], b"model") if !root_seen && container => {
                root_seen = true;
                let attrs = attributes(element)?;
                model.unit = match attrs.get("unit").map(String::as_str) {
                    Some("micron") => MeshUnit::Micron,
                    Some("centimeter") => MeshUnit::Centimeter,
                    Some("meter") => MeshUnit::Meter,
                    Some("inch") => MeshUnit::Inch,
                    Some("foot") => MeshUnit::Foot,
                    None | Some("millimeter") => MeshUnit::Millimeter,
                    _ => return Err("Unsupported 3MF model unit".into()),
                };
                if let Some(required) = attrs.get("requiredextensions") {
                    for prefix in required.split_ascii_whitespace() {
                        let namespace = attrs.get(&format!("xmlns:{prefix}")).map(String::as_str);
                        if !matches!(namespace, Some(PRODUCTION | MATERIAL)) {
                            return Err(format!(
                                "The 3MF requires an unsupported extension ({prefix})"
                            ));
                        }
                    }
                }
                Tag::Model
            }
            ([], _) => return Err("A 3MF model needs one model root element".into()),
            ([Tag::Model], b"resources") => Tag::Resources,
            ([Tag::Model], b"build") => Tag::Build,
            ([Tag::Model, Tag::Resources], b"object") => {
                let id = unsigned(required(&attributes(element)?, "id")?)?;
                if id == 0
                    || model.objects.insert(id, Object::default()).is_some()
                    || model.objects.len() > MAX_REFERENCES
                {
                    return Err("The 3MF has invalid, duplicate, or too many object IDs".into());
                }
                active_object = Some(id);
                Tag::Object
            }
            ([Tag::Model, Tag::Resources, Tag::Object], b"mesh") => Tag::Mesh,
            ([Tag::Model, Tag::Resources, Tag::Object], b"components") => Tag::Components,
            ([Tag::Model, Tag::Resources, Tag::Object, Tag::Mesh], b"vertices") => Tag::Vertices,
            ([Tag::Model, Tag::Resources, Tag::Object, Tag::Mesh], b"triangles") => Tag::Triangles,
            (
                [
                    Tag::Model,
                    Tag::Resources,
                    Tag::Object,
                    Tag::Mesh,
                    Tag::Vertices,
                ],
                b"vertex",
            ) => {
                let attrs = attributes(element)?;
                let object = model
                    .objects
                    .get_mut(&active_object.expect("object parent"))
                    .expect("registered object");
                if object.mesh.vertices.len() >= MAX_MESH_VERTICES {
                    return Err("A 3MF resource exceeds the vertex budget".into());
                }
                let coordinate = |name| -> Result<f64, String> {
                    Ok(number(required(&attrs, name)?)? * model.unit.to_mm())
                };
                object
                    .mesh
                    .vertices
                    .push([coordinate("x")?, coordinate("y")?, coordinate("z")?]);
                Tag::Other
            }
            (
                [
                    Tag::Model,
                    Tag::Resources,
                    Tag::Object,
                    Tag::Mesh,
                    Tag::Triangles,
                ],
                b"triangle",
            ) => {
                let attrs = attributes(element)?;
                let object = model
                    .objects
                    .get_mut(&active_object.expect("object parent"))
                    .expect("registered object");
                if object.mesh.triangles.len() >= MAX_MESH_TRIANGLES {
                    return Err("A 3MF resource exceeds the triangle budget".into());
                }
                let index = |name| unsigned(required(&attrs, name)?);
                object
                    .mesh
                    .triangles
                    .push([index("v1")?, index("v2")?, index("v3")?]);
                Tag::Other
            }
            ([Tag::Model, Tag::Resources, Tag::Object, Tag::Components], b"component") => {
                let object = model
                    .objects
                    .get_mut(&active_object.expect("object parent"))
                    .expect("registered object");
                push_item(&mut object.parts, element, model.unit, reader.resolver())?;
                Tag::Other
            }
            ([Tag::Model, Tag::Build], b"item") => {
                push_item(&mut model.build, element, model.unit, reader.resolver())?;
                Tag::Other
            }
            _ => Tag::Other,
        };
        if container {
            if parents.len() >= MAX_DEPTH {
                return Err("The 3MF XML is nested too deeply".into());
            }
            parents.push(tag);
        }
    }
    for object in model.objects.values() {
        if !object.mesh.triangles.is_empty() && !object.parts.is_empty() {
            return Err("A 3MF object cannot mix mesh triangles and components".into());
        }
    }
    Ok(model)
}

fn push_item(
    items: &mut Vec<Item>,
    element: &BytesStart<'_>,
    unit: MeshUnit,
    namespaces: &NamespaceResolver,
) -> Result<(), String> {
    if items.len() >= MAX_REFERENCES {
        return Err("The 3MF has too many build or component references".into());
    }
    let attrs = attributes(element)?;
    let mut path = None;
    for attribute in element.attributes() {
        let attribute = attribute.map_err(|error| error.to_string())?;
        let (namespace, local) = namespaces.resolve_attribute(attribute.key);
        if matches!(namespace, ResolveResult::Bound(namespace) if namespace.0 == PRODUCTION.as_bytes())
            && local.as_ref() == b"path"
        {
            if path.is_some() {
                return Err("A 3MF object has more than one Production path".into());
            }
            let value = attribute
                .normalized_value(XmlVersion::Implicit1_0)
                .map_err(|error| error.to_string())?;
            path = Some(part_path(&value)?);
        }
    }
    items.push(Item {
        object: unsigned(required(&attrs, "objectid")?)?,
        path,
        transform: Affine::parse(attrs.get("transform"), unit)?,
    });
    Ok(())
}

fn attributes(element: &BytesStart<'_>) -> Result<BTreeMap<String, String>, String> {
    element
        .attributes()
        .map(|attribute| {
            let attribute = attribute.map_err(|error| error.to_string())?;
            let key =
                std::str::from_utf8(attribute.key.as_ref()).map_err(|error| error.to_string())?;
            let value = attribute
                .normalized_value(XmlVersion::Implicit1_0)
                .map_err(|error| error.to_string())?;
            Ok((key.to_owned(), value.into_owned()))
        })
        .collect()
}

fn required<'a>(attrs: &'a BTreeMap<String, String>, key: &str) -> Result<&'a str, String> {
    attrs
        .get(key)
        .map(String::as_str)
        .ok_or_else(|| format!("A 3MF element is missing {key}"))
}

fn unsigned(value: &str) -> Result<u32, String> {
    value
        .parse()
        .map_err(|_| "A 3MF index must be a nonnegative integer".into())
}

fn number(value: &str) -> Result<f64, String> {
    value
        .parse::<f64>()
        .ok()
        .filter(|value| value.is_finite())
        .ok_or_else(|| "A 3MF coordinate or transform is not finite".into())
}
