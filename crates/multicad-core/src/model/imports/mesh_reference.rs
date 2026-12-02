//! A mesh reference keeps a visual triangle soup and a rigid placement in the
//! document. It has no body output or manufacturing topology.
use super::{
    compact,
    mesh_file::{
        ImportedMesh, MAX_MESH_TRIANGLES, MAX_MESH_VERTICES, MeshFormat, MeshGeometry, MeshUnit,
    },
};
use crate::{
    commands::{Actor, CommandError, Request, Session},
    document::{Definition, Document, DocumentError, Entity, EntityData, EntityId, Mutation},
    model::{ModelPrepared, NumericTransform, RigidPose, common::parameter_links, source::invalid},
    parameters::EvaluatedParameters,
    project_file::{ContentHash, FileLimits},
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

pub const MESH_REFERENCE_KIND: &str = "import.mesh_reference";
pub const MESH_REFERENCE_CAPABILITY: &str = "import.mesh_reference.1";
const MAX_PACKED_TEXT: usize = 12 * 1024 * 1024;
const MAX_MESH_BINARY: usize = 8 + MAX_MESH_VERTICES * 24 + MAX_MESH_TRIANGLES * 12;
const MAX_MOVES: usize = 256;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MeshReference {
    pub source_name: String,
    pub format: MeshFormat,
    pub source_unit: MeshUnit,
    /// SHA-256 of the indexed geometry, before applying source units or pose.
    pub geometry_hash: ContentHash,
    /// Little-endian indexed mesh, compressed and encoded inside this entity.
    packed: String,
    pub placement: Vec<NumericTransform>,
}

impl MeshReference {
    pub fn from_import(source_name: String, mesh: &ImportedMesh) -> Result<Self, DocumentError> {
        mesh.geometry.validate().map_err(invalid)?;
        let mut bytes = Vec::with_capacity(
            8 + mesh.geometry.vertices.len() * 24 + mesh.geometry.triangles.len() * 12,
        );
        bytes.extend_from_slice(&(mesh.geometry.vertices.len() as u32).to_le_bytes());
        bytes.extend_from_slice(&(mesh.geometry.triangles.len() as u32).to_le_bytes());
        for coordinate in mesh.geometry.vertices.iter().flatten() {
            bytes.extend_from_slice(&coordinate.to_le_bytes());
        }
        for index in mesh.geometry.triangles.iter().flatten() {
            bytes.extend_from_slice(&index.to_le_bytes());
        }
        let reference = Self {
            source_name,
            format: mesh.format,
            source_unit: mesh.declared_unit.unwrap_or_default(),
            geometry_hash: ContentHash::of(&bytes),
            packed: compact::encode(&miniz_oxide::deflate::compress_to_vec(&bytes, 6)),
            placement: vec![],
        };
        reference.validate()?;
        Ok(reference)
    }

    pub(crate) fn validate(&self) -> Result<(), DocumentError> {
        if self.source_name.trim().is_empty() || self.source_name.len() > 1024 {
            return Err(invalid("Enter a source file name for the mesh reference"));
        }
        if self.packed.is_empty() || self.packed.len() > MAX_PACKED_TEXT {
            return Err(invalid("The mesh is too large to embed in this project"));
        }
        if self.placement.len() > MAX_MOVES {
            return Err(invalid(
                "The mesh reference reaches its placement history limit",
            ));
        }
        for transform in &self.placement {
            transform.validate()?;
        }
        Ok(())
    }

    pub fn geometry_mm(&self) -> Result<MeshGeometry, DocumentError> {
        self.validate()?;
        let error = || invalid("The embedded mesh is malformed or fails its geometry hash");
        let source = compact::decode(&self.packed).ok_or_else(error)?;
        let bytes = miniz_oxide::inflate::decompress_to_vec_with_limit(&source, MAX_MESH_BINARY)
            .map_err(|_| error())?;
        if ContentHash::of(&bytes) != self.geometry_hash {
            return Err(error());
        }
        let (header, bytes) = bytes.split_at_checked(8).ok_or_else(error)?;
        let counts = header.as_chunks::<4>().0;
        let vertices = u32::from_le_bytes(counts[0]) as usize;
        let triangles = u32::from_le_bytes(counts[1]) as usize;
        if vertices > MAX_MESH_VERTICES
            || triangles > MAX_MESH_TRIANGLES
            || bytes.len() != vertices * 24 + triangles * 12
        {
            return Err(error());
        }
        let (positions, indices) = bytes.split_at(vertices * 24);
        let scale = if self.format == MeshFormat::Stl {
            self.source_unit.to_mm()
        } else {
            1.
        };
        let mesh = MeshGeometry {
            vertices: positions
                .as_chunks::<24>()
                .0
                .iter()
                .map(|position| {
                    let values = position.as_chunks::<8>().0;
                    std::array::from_fn(|axis| f64::from_le_bytes(values[axis]) * scale)
                })
                .collect(),
            triangles: indices
                .as_chunks::<12>()
                .0
                .iter()
                .map(|triangle| {
                    let values = triangle.as_chunks::<4>().0;
                    std::array::from_fn(|corner| u32::from_le_bytes(values[corner]))
                })
                .collect(),
        };
        mesh.validate().map_err(invalid)?;
        Ok(mesh)
    }

    pub fn pose(&self, parameters: &EvaluatedParameters) -> Result<RigidPose, DocumentError> {
        self.placement
            .iter()
            .try_fold(RigidPose::default(), |pose, transform| {
                pose.then(transform.resolve(parameters)?)
            })
    }

    fn data(&self) -> Result<EntityData, DocumentError> {
        self.validate()?;
        Ok(EntityData::Extension {
            definition: Definition {
                type_id: MESH_REFERENCE_KIND.into(),
                schema_version: 1,
                data: serde_json::to_value(self).map_err(|error| invalid(error.to_string()))?,
            },
            inputs: parameter_links(
                self.placement
                    .iter()
                    .flat_map(NumericTransform::dimensions)
                    .collect(),
            ),
        })
    }
}

pub fn is_mesh_reference(entity: &Entity) -> bool {
    matches!(&entity.data, EntityData::Extension { definition, .. } if definition.type_id == MESH_REFERENCE_KIND)
}

pub fn mesh_references(document: &Document) -> impl Iterator<Item = &Entity> {
    document
        .entities()
        .filter(|entity| is_mesh_reference(entity))
}

pub fn read_mesh_reference(
    document: &Document,
    id: EntityId,
) -> Result<MeshReference, DocumentError> {
    let Some(EntityData::Extension { definition, inputs }) =
        document.get(id).map(|entity| &entity.data)
    else {
        return Err(invalid("Choose an existing mesh reference"));
    };
    if definition.type_id != MESH_REFERENCE_KIND || definition.schema_version != 1 {
        return Err(invalid("Unsupported mesh-reference source"));
    }
    let reference: MeshReference = serde_json::from_value(definition.data.clone())
        .map_err(|error| invalid(error.to_string()))?;
    reference.validate()?;
    if *inputs
        != parameter_links(
            reference
                .placement
                .iter()
                .flat_map(NumericTransform::dimensions)
                .collect(),
        )
    {
        return Err(invalid(
            "Mesh-reference placement inputs disagree with its source",
        ));
    }
    Ok(reference)
}

#[cfg(test)]
#[test]
fn corrupt_embedded_mesh_cannot_be_written_as_a_project() {
    let mesh = super::mesh_file::decode_mesh_file(
        MeshFormat::Stl,
        b"solid frame\nfacet normal 0 0 1\nouter loop\nvertex 0 0 0\nvertex 2 0 0\nvertex 0 1 0\nendloop\nendfacet\nendsolid frame\n",
    )
    .unwrap();
    let mut reference = MeshReference::from_import("frame.stl".into(), &mesh).unwrap();
    reference.geometry_hash = ContentHash::of(b"other geometry");
    let mut document = Document::new("Embedded mesh").unwrap();
    document
        .insert(Entity::new("Frame", reference.data().unwrap()))
        .unwrap();
    let project = crate::project_file::ProjectFile::new(document).unwrap();
    let mut archive = Vec::new();
    let error = crate::project_file::write(&project, &mut archive, FileLimits::default())
        .expect_err("the mesh hash must be checked before writing");
    assert!(error.to_string().contains("geometry hash"), "{error}");
    assert!(archive.is_empty());
}

pub fn prepare_mesh_reference(
    session: &Session,
    expected_revision: u64,
    actor: Actor,
    id: EntityId,
    name: String,
    reference: &MeshReference,
) -> Result<ModelPrepared, CommandError> {
    if id.is_nil() || id == session.document().id() || session.document().get(id).is_some() {
        return Err(invalid("A new mesh reference requires a new identity").into());
    }
    reference.geometry_mm()?;
    reference.pose(session.parameters())?;
    let mut entity = Entity::new(name, reference.data()?);
    entity.id = id;
    let prepared = session.prepare(Request {
        expected_revision,
        actor,
        label: "Place mesh reference".into(),
        edits: vec![Mutation::Insert(entity)],
    })?;
    if serde_json::to_vec(prepared.document())
        .map_err(|error| invalid(error.to_string()))?
        .len() as u64
        > FileLimits::default().maximum_source_bytes
    {
        return Err(
            invalid("Embedding the mesh would exceed the project's source size limit").into(),
        );
    }
    Ok(ModelPrepared {
        prepared,
        outputs: vec![],
    })
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MeshReferenceMove {
    pub reference: EntityId,
    pub parameters: NumericTransform,
}

pub fn move_mesh_references(
    document: &Document,
    parameters: &EvaluatedParameters,
    requests: &[MeshReferenceMove],
) -> Result<Vec<Entity>, DocumentError> {
    let mut seen = BTreeSet::new();
    requests
        .iter()
        .map(|request| {
            if !seen.insert(request.reference) {
                return Err(invalid("A mesh reference can move once per action"));
            }
            let mut reference = read_mesh_reference(document, request.reference)?;
            reference.placement.push(request.parameters.clone());
            reference.pose(parameters)?;
            let mut entity = document
                .get(request.reference)
                .expect("read reference")
                .clone();
            entity.data = reference.data()?;
            Ok(entity)
        })
        .collect()
}
