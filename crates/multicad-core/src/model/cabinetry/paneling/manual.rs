//! Authored stock crops and wall placements. Installed rectangles and cut
//! blanks are derived from the same crop and rotation.
use super::*;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PanelingTurn {
    #[default]
    Zero,
    Quarter,
    Half,
    ThreeQuarters,
}

impl PanelingTurn {
    pub fn next(self) -> Self {
        match self {
            Self::Zero => Self::Quarter,
            Self::Quarter => Self::Half,
            Self::Half => Self::ThreeQuarters,
            Self::ThreeQuarters => Self::Zero,
        }
    }

    pub fn degrees(self) -> u16 {
        match self {
            Self::Zero => 0,
            Self::Quarter => 90,
            Self::Half => 180,
            Self::ThreeQuarters => 270,
        }
    }

    fn stock_edges(self) -> [usize; 4] {
        match self {
            Self::Zero => [0, 1, 2, 3],
            Self::Quarter => [3, 2, 0, 1],
            Self::Half => [1, 0, 3, 2],
            Self::ThreeQuarters => [2, 3, 1, 0],
        }
    }

    fn axes(self) -> [usize; 2] {
        let [u, _, v, _] = self.stock_edges();
        [u / 2, v / 2]
    }

    pub(super) fn grain(self, grain: GrainAxis) -> GrainAxis {
        match (self.axes(), grain) {
            ([1, 0], GrainAxis::U) => GrainAxis::V,
            ([1, 0], GrainAxis::V) => GrainAxis::U,
            _ => grain,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelingRect {
    pub min: [f64; 2],
    pub max: [f64; 2],
}

impl PanelingRect {
    pub fn size(self) -> [f64; 2] {
        std::array::from_fn(|i| self.max[i] - self.min[i])
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelingTile {
    pub body: EntityId,
    pub feature: EntityId,
    /// Lower-left corner of the installed rectangle in wall coordinates.
    pub origin_mm: [f64; 2],
    pub turn: PanelingTurn,
    /// Kept material in the unturned stock's installed cover coordinates.
    pub crop: PanelingRect,
}

impl PanelingTile {
    pub fn new(origin_mm: [f64; 2], stock_cover_mm: [f64; 2]) -> Self {
        Self {
            body: EntityId::new(),
            feature: EntityId::new(),
            origin_mm,
            turn: PanelingTurn::Zero,
            crop: PanelingRect {
                min: [0.; 2],
                max: stock_cover_mm,
            },
        }
    }

    pub fn installed(self) -> PanelingRect {
        let size = self.crop.size();
        let axes = self.turn.axes();
        PanelingRect {
            min: self.origin_mm,
            max: std::array::from_fn(|i| self.origin_mm[i] + size[axes[i]]),
        }
    }

    /// Trim by wall coordinates, preserving exactly the surviving stock edges.
    pub fn trim(&mut self, wall_mm: [f64; 2]) -> Result<(), DocumentError> {
        let rect = self.installed();
        let lo = rect.min.map(|v| v.max(0.));
        let hi: [f64; 2] = std::array::from_fn(|i| rect.max[i].min(wall_mm[i]));
        if (0..2).any(|i| !bounded_size(hi[i] - lo[i])) {
            return Err(invalid("Move the piece onto the wall before trimming it"));
        }
        let cuts = [
            lo[0] - rect.min[0],
            rect.max[0] - hi[0],
            lo[1] - rect.min[1],
            rect.max[1] - hi[1],
        ];
        for (edge, amount) in self.turn.stock_edges().into_iter().zip(cuts) {
            if edge % 2 == 0 {
                self.crop.min[edge / 2] += amount;
            } else {
                self.crop.max[edge / 2] -= amount;
            }
        }
        self.origin_mm = lo;
        Ok(())
    }

    /// Resize around a retained factory edge when only one remains on the
    /// selected axis. This can move the lower-left corner if that edge is high.
    pub fn resize(
        &mut self,
        axis: usize,
        size_mm: f64,
        stock_cover: [f64; 2],
    ) -> Result<(), DocumentError> {
        if axis >= 2 {
            return Err(invalid("Choose the piece width or height"));
        }
        let edges = self.turn.stock_edges();
        let [low, high] = [edges[axis * 2], edges[axis * 2 + 1]];
        let source = low / 2;
        let previous = self.crop.size()[source];
        let mut crop = self.crop;
        let preserve_end = crop.min[source] > MIN_SIZE_MM
            && (crop.max[source] - stock_cover[source]).abs() <= MIN_SIZE_MM;
        let preserved = if preserve_end {
            crop.min[source] = crop.max[source] - size_mm;
            source * 2 + 1
        } else {
            crop.max[source] = crop.min[source] + size_mm;
            source * 2
        };
        if !bounded_size(size_mm) || crop.min[source] < 0. || crop.max[source] > stock_cover[source]
        {
            return Err(invalid("Piece size must fit the stock cover"));
        }
        self.crop = crop;
        if preserved == high {
            self.origin_mm[axis] += previous - size_mm;
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EditablePaneling {
    pub input: PanelingInput,
    pub tiles: Vec<PanelingTile>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum PanelingIssue {
    Outside(usize),
    Overlap {
        first: usize,
        second: usize,
        rect: PanelingRect,
    },
    Gap(PanelingRect),
    Seam {
        first: usize,
        second: usize,
        edges: [PanelingSeamSide; 2],
        segment: [[f64; 2]; 2],
    },
}

pub struct PanelingDraft {
    pub plan: PanelingPlan,
    pub issues: Vec<PanelingIssue>,
}

pub fn paneling_stock_cover(
    document: &Document,
    input: &PanelingInput,
) -> Result<[f64; 2], DocumentError> {
    let layout = paneling_stock(document, input)?.layout;
    Ok([layout.cover_length_mm, layout.cover_width_mm])
}

impl EditablePaneling {
    pub fn automatic(document: &Document, input: &PanelingInput) -> Result<Self, DocumentError> {
        let plan = plan_paneling(document, input)?;
        let cover = paneling_stock_cover(document, input)?;
        let tiles = plan
            .pieces
            .iter()
            .map(|&piece| tile_from_piece(piece, cover))
            .collect();
        Ok(Self {
            input: input.clone(),
            tiles,
        })
    }
}

pub(super) fn tile_from_piece(piece: PanelingPiece, cover: [f64; 2]) -> PanelingTile {
    let mut tile = PanelingTile::new([piece.u_mm, piece.v_mm], cover);
    for (axis, size) in [piece.cover_length_mm, piece.cover_width_mm]
        .into_iter()
        .enumerate()
    {
        match (
            piece.factory_edges[axis * 2],
            piece.factory_edges[axis * 2 + 1],
        ) {
            (None, None) => tile.crop.min[axis] = (cover[axis] - size) / 2.,
            (None, Some(_)) => tile.crop.min[axis] = cover[axis] - size,
            _ => {}
        }
        tile.crop.max[axis] = tile.crop.min[axis] + size;
    }
    tile
}

/// Keep geometry available to the 2D editor even when the arrangement has
/// conflicts. Invalid dimensions and unsupported stock remain hard errors.
pub fn draft_paneling(
    document: &Document,
    layout: &EditablePaneling,
) -> Result<PanelingDraft, DocumentError> {
    let stock = paneling_stock(document, &layout.input)?;
    draft_against(layout, &stock)
}

pub(super) fn draft_against(
    layout: &EditablePaneling,
    stock: &PanelingStock,
) -> Result<PanelingDraft, DocumentError> {
    if !bounded_size(layout.input.width_mm)
        || !bounded_size(layout.input.height_mm)
        || !bounded_origin(layout.input.origin_mm)
    {
        return Err(invalid(
            "Enter positive paneling dimensions and an origin within model bounds",
        ));
    }
    validate_paneling_stock(&layout.input, stock)?;
    let cover = [stock.layout.cover_length_mm, stock.layout.cover_width_mm];
    let wall = [layout.input.width_mm, layout.input.height_mm];
    let tolerance = roundoff(wall[0].max(wall[1]), cover[0].max(cover[1])).max(1e-7);
    if layout.tiles.len() > MAX_PANELING_PIECES {
        return Err(invalid("Paneling exceeds the 512-piece layout limit"));
    }
    let mut ids = BTreeSet::new();
    let mut pieces = Vec::with_capacity(layout.tiles.len());
    let mut rects = Vec::with_capacity(layout.tiles.len());
    let mut issues = Vec::new();
    for (index, tile) in layout.tiles.iter().enumerate() {
        if [tile.body, tile.feature]
            .into_iter()
            .any(|id| id.is_nil() || !ids.insert(id))
        {
            return Err(invalid("Paneling tiles need distinct identities"));
        }
        let size = tile.crop.size();
        if !tile
            .origin_mm
            .iter()
            .all(|coordinate| coordinate.abs() <= MODEL_LIMIT_MM)
            || (0..2).any(|i| {
                !bounded_size(size[i])
                    || tile.crop.min[i] < -tolerance
                    || tile.crop.max[i] > cover[i] + tolerance
            })
        {
            return Err(invalid("Each piece needs a crop that fits the panel stock"));
        }
        let factory_edges = std::array::from_fn(|edge| {
            let axis = edge / 2;
            let distance = if edge % 2 == 0 {
                tile.crop.min[axis]
            } else {
                cover[axis] - tile.crop.max[axis]
            };
            (distance.abs() <= tolerance).then_some(stock.layout.edges[edge])
        });
        let [u, v] = tile.origin_mm;
        let unturned = PanelingPiece {
            course: 1,
            position: index + 1,
            u_mm: u,
            v_mm: v,
            cover_length_mm: size[0],
            cover_width_mm: size[1],
            cut_length_mm: size[0],
            cut_width_mm: size[1],
            factory_edges,
        };
        let cut = [
            blank_size(unturned, &stock.layout, stock.physical[0], cover[0], 0)?,
            blank_size(unturned, &stock.layout, stock.physical[1], cover[1], 1)?,
        ];
        let [a, b] = tile.turn.axes();
        pieces.push(PanelingPiece {
            cover_length_mm: size[a],
            cover_width_mm: size[b],
            cut_length_mm: cut[a],
            cut_width_mm: cut[b],
            factory_edges: tile.turn.stock_edges().map(|edge| factory_edges[edge]),
            ..unturned
        });
        let rect = tile.installed();
        if (0..2).any(|i| rect.min[i] < 0. || rect.max[i] > wall[i] + tolerance) {
            issues.push(PanelingIssue::Outside(index));
        }
        rects.push(rect);
    }
    number_pieces(&mut pieces, tolerance);
    for (first, a) in rects.iter().enumerate() {
        for (second, b) in rects.iter().enumerate().skip(first + 1) {
            if issues.len() >= 128 {
                break;
            }
            if let Some(issue) =
                shared_edges(first, *a, second, *b, &pieces, &stock.layout, tolerance)
            {
                issues.push(issue);
            }
        }
    }
    if let Some(gap) = first_gap(&rects, wall, tolerance) {
        issues.push(PanelingIssue::Gap(gap));
    }
    Ok(PanelingDraft {
        plan: PanelingPlan {
            input: layout.input.clone(),
            thickness_mm: stock.thickness_mm,
            grain: stock.grain,
            pieces,
        },
        issues,
    })
}

fn number_pieces(pieces: &mut [PanelingPiece], tolerance: f64) {
    let mut order: Vec<_> = (0..pieces.len()).collect();
    order.sort_by(|&a, &b| {
        pieces[a]
            .v_mm
            .total_cmp(&pieces[b].v_mm)
            .then(pieces[a].u_mm.total_cmp(&pieces[b].u_mm))
    });
    let mut course = 0;
    let mut position = 0;
    let mut previous = f64::NEG_INFINITY;
    for index in order {
        let tile = &mut pieces[index];
        if tile.v_mm - previous > tolerance {
            course += 1;
            position = 0;
            previous = tile.v_mm;
        }
        position += 1;
        tile.course = course;
        tile.position = position;
    }
}

fn shared_edges(
    first: usize,
    a: PanelingRect,
    second: usize,
    b: PanelingRect,
    pieces: &[PanelingPiece],
    stock: &PanelStockLayout,
    tolerance: f64,
) -> Option<PanelingIssue> {
    use PanelEdgeName::{UEnd, UStart, VEnd, VStart};
    use PanelEdgeProfile::Square;
    let intersection = PanelingRect {
        min: std::array::from_fn(|i| a.min[i].max(b.min[i])),
        max: std::array::from_fn(|i| a.max[i].min(b.max[i])),
    };
    if intersection.size().into_iter().all(|size| size > tolerance) {
        return Some(PanelingIssue::Overlap {
            first,
            second,
            rect: intersection,
        });
    }
    for (axis, [start, end]) in [[UStart, UEnd], [VStart, VEnd]].into_iter().enumerate() {
        let cross = 1 - axis;
        if intersection.max[cross] - intersection.min[cross] <= tolerance {
            continue;
        }
        let (position, edges) = if (a.max[axis] - b.min[axis]).abs() <= tolerance {
            (a.max[axis], [end, start])
        } else if (b.max[axis] - a.min[axis]).abs() <= tolerance {
            (b.max[axis], [start, end])
        } else {
            continue;
        };
        let sides = [
            PanelingSeamSide::new(pieces[first], edges[0]),
            PanelingSeamSide::new(pieces[second], edges[1]),
        ];
        let plain_stock = stock.edges.iter().all(|edge| *edge == Square);
        let plain_seam = sides
            .iter()
            .all(|side| side.profile.unwrap_or(Square) == Square);
        if !(plain_stock && plain_seam) && seam(pieces[first], pieces[second], edges).is_err() {
            let at = |crossing| {
                if axis == 0 {
                    [position, crossing]
                } else {
                    [crossing, position]
                }
            };
            return Some(PanelingIssue::Seam {
                first,
                second,
                edges: sides,
                segment: [at(intersection.min[cross]), at(intersection.max[cross])],
            });
        }
    }
    None
}

fn first_gap(rects: &[PanelingRect], wall: [f64; 2], tolerance: f64) -> Option<PanelingRect> {
    let mut stops = vec![0., wall[0]];
    for rect in rects {
        stops.extend([
            rect.min[0].clamp(0., wall[0]),
            rect.max[0].clamp(0., wall[0]),
        ]);
    }
    stops.sort_by(f64::total_cmp);
    for x in stops.windows(2) {
        if x[1] - x[0] <= tolerance {
            continue;
        }
        let mut spans: Vec<_> = rects
            .iter()
            .filter(|r| r.min[0] <= x[0] + tolerance && r.max[0] >= x[1] - tolerance)
            .map(|r| [r.min[1].clamp(0., wall[1]), r.max[1].clamp(0., wall[1])])
            .collect();
        spans.sort_by(|a, b| a[0].total_cmp(&b[0]));
        let mut y = 0.;
        for [start, end] in spans.into_iter().chain([[wall[1], wall[1]]]) {
            if start - y > tolerance {
                return Some(PanelingRect {
                    min: [x[0], y],
                    max: [x[1], start],
                });
            }
            y = y.max(end);
        }
    }
    None
}
