//! Bar nesting (CAD-443): a 1D cutting-stock plan per profile stock with
//! saw kerf. Pieces are the measured overall member lengths. Every cut
//! takes the stock's kerf: a bar holding pieces `l1..ln` uses
//! `Σ li + n k`, except that the last cut needs no kerf when its piece
//! ends exactly at the bar end. Pieces are placed first-fit decreasing,
//! longest first, which is deterministic but not proven minimal; the plan
//! reports the lower bound `ceil(Σ (li + k) / (L + k))` next to the bars
//! used so a gap is visible.
use multicad_core::document::EntityId;

pub use multicad_core::materials::DEFAULT_SAW_KERF_MM as DEFAULT_KERF_MM;
/// Length comparisons in nesting: 1e-6 mm.
const FIT_MM: f64 = 1e-6;

/// One piece to cut: a member with its cut-group mark.
#[derive(Clone, Debug, PartialEq)]
pub struct NestPiece {
    pub part: EntityId,
    pub name: String,
    pub mark: String,
    pub length_mm: f64,
}

/// One stock bar and the pieces cut from it, in cutting order.
#[derive(Clone, Debug, PartialEq)]
pub struct NestedBar {
    pub pieces: Vec<NestPiece>,
    /// Bar length taken by kerfs.
    pub kerf_total_mm: f64,
    /// What remains of the bar after the last cut.
    pub offcut_mm: f64,
}
impl NestedBar {
    /// "A×2 + B" in cutting order, consecutive equal marks counted.
    pub fn summary(&self) -> String {
        let mut parts: Vec<(String, usize)> = vec![];
        for p in &self.pieces {
            match parts.last_mut() {
                Some((mark, n)) if *mark == p.mark => *n += 1,
                _ => parts.push((p.mark.clone(), 1)),
            }
        }
        parts
            .into_iter()
            .map(|(m, n)| if n == 1 { m } else { format!("{m}×{n}") })
            .collect::<Vec<_>>()
            .join(" + ")
    }
}

/// The nesting plan of one stock.
#[derive(Clone, Debug, PartialEq)]
pub struct StockNesting {
    pub stock: EntityId,
    pub stock_name: String,
    pub designation: String,
    pub bar_length_mm: f64,
    pub kerf_mm: f64,
    /// Whether the kerf is the default rather than set on the stock.
    pub default_kerf: bool,
    pub bars: Vec<NestedBar>,
    /// Pieces longer than one bar: they cannot be cut from this stock.
    pub too_long: Vec<NestPiece>,
    /// `ceil(Σ (l + k) / (L + k))` over the placed pieces.
    pub lower_bound_bars: usize,
    pub pieces_mm: f64,
    pub offcut_total_mm: f64,
}
impl StockNesting {
    /// "3 bars of 6000 mm: bar 1 = A×2 + B, offcut 412 mm; …"
    pub fn summary(&self) -> String {
        let bars: Vec<String> = self
            .bars
            .iter()
            .enumerate()
            .map(|(i, b)| {
                format!(
                    "bar {} = {}, offcut {} mm",
                    i + 1,
                    b.summary(),
                    mm(b.offcut_mm)
                )
            })
            .collect();
        format!(
            "{} bar{} of {} mm: {}",
            self.bars.len(),
            if self.bars.len() == 1 { "" } else { "s" },
            mm(self.bar_length_mm),
            bars.join("; ")
        )
    }
}

fn mm(v: f64) -> String {
    let s = format!("{v:.1}");
    s.trim_end_matches('0').trim_end_matches('.').to_owned()
}

/// Bar length a piece takes on a bar with `used` already taken, or `None`
/// when it does not fit: the piece and its kerf, or the piece alone when
/// it ends exactly at the bar end.
fn take(used: f64, length: f64, bar: f64, kerf: f64) -> Option<f64> {
    if used + length + kerf <= bar + FIT_MM {
        Some(length + kerf)
    } else if used + length <= bar + FIT_MM {
        Some(bar - used)
    } else {
        None
    }
}

/// Nest pieces of one stock: first-fit decreasing on length, ties by mark
/// then name, so the plan does not depend on document order.
pub fn nest(
    stock: EntityId,
    stock_name: String,
    designation: String,
    bar_length_mm: f64,
    kerf_mm: Option<f64>,
    mut pieces: Vec<NestPiece>,
) -> StockNesting {
    let kerf = kerf_mm.unwrap_or(DEFAULT_KERF_MM);
    pieces.sort_by(|a, b| {
        b.length_mm
            .total_cmp(&a.length_mm)
            .then_with(|| a.mark.cmp(&b.mark))
            .then_with(|| a.name.cmp(&b.name))
    });
    let mut bars: Vec<(f64, NestedBar)> = vec![];
    let mut too_long = vec![];
    for piece in pieces {
        if piece.length_mm > bar_length_mm + FIT_MM {
            too_long.push(piece);
            continue;
        }
        let slot = bars.iter_mut().find_map(|(used, bar)| {
            take(*used, piece.length_mm, bar_length_mm, kerf).map(|t| (used, bar, t))
        });
        match slot {
            Some((used, bar, taken)) => {
                *used += taken;
                bar.pieces.push(piece);
            }
            None => {
                let taken = take(0., piece.length_mm, bar_length_mm, kerf).unwrap_or(bar_length_mm);
                bars.push((
                    taken,
                    NestedBar {
                        pieces: vec![piece],
                        kerf_total_mm: 0.,
                        offcut_mm: 0.,
                    },
                ));
            }
        }
    }
    let bars: Vec<NestedBar> = bars
        .into_iter()
        .map(|(used, mut bar)| {
            let length: f64 = bar.pieces.iter().map(|p| p.length_mm).sum();
            bar.kerf_total_mm = used - length;
            bar.offcut_mm = (bar_length_mm - used).max(0.);
            bar
        })
        .collect();
    let placed: Vec<f64> = bars
        .iter()
        .flat_map(|b| b.pieces.iter().map(|p| p.length_mm))
        .collect();
    let pieces_mm: f64 = placed.iter().sum();
    let demand: f64 = placed.iter().map(|l| l + kerf).sum();
    let lower_bound_bars = if placed.is_empty() {
        0
    } else {
        ((demand - FIT_MM) / (bar_length_mm + kerf)).ceil().max(1.) as usize
    };
    StockNesting {
        stock,
        stock_name,
        designation,
        bar_length_mm,
        kerf_mm: kerf,
        default_kerf: kerf_mm.is_none(),
        offcut_total_mm: bars.iter().map(|b| b.offcut_mm).sum(),
        bars,
        too_long,
        lower_bound_bars,
        pieces_mm,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn piece(mark: &str, length_mm: f64) -> NestPiece {
        NestPiece {
            part: EntityId::new(),
            name: format!("{mark} part"),
            mark: mark.into(),
            length_mm,
        }
    }
    fn plan(kerf: Option<f64>, pieces: Vec<NestPiece>) -> StockNesting {
        nest(
            EntityId::new(),
            "SHS".into(),
            "SHS 40×40×2".into(),
            6000.,
            kerf,
            pieces,
        )
    }

    #[test]
    fn every_cut_takes_the_kerf_and_offcuts_add_up() {
        // Three 2000 mm pieces need 6000 + 3 × 3 mm: the third does not fit
        // the first bar once the kerf is counted.
        let p = plan(
            None,
            vec![piece("A", 2000.), piece("A", 2000.), piece("A", 2000.)],
        );
        assert_eq!(p.kerf_mm, 3.);
        assert!(p.default_kerf);
        assert_eq!(p.bars.len(), 2);
        assert_eq!(p.bars[0].pieces.len(), 2);
        assert_eq!(p.bars[0].kerf_total_mm, 6.);
        assert_eq!(p.bars[0].offcut_mm, 6000. - 4000. - 6.);
        assert_eq!(p.bars[1].offcut_mm, 6000. - 2000. - 3.);
        assert_eq!(p.lower_bound_bars, 2);
        // Without kerf they fill one bar exactly.
        let p = plan(
            Some(0.),
            vec![piece("A", 2000.), piece("A", 2000.), piece("A", 2000.)],
        );
        assert_eq!(p.bars.len(), 1);
        assert_eq!(p.bars[0].offcut_mm, 0.);
        // A last piece ending exactly at the bar end needs no kerf.
        let p = plan(Some(3.), vec![piece("A", 2997.), piece("B", 3000.)]);
        assert_eq!(p.bars.len(), 1);
        assert_eq!(p.bars[0].offcut_mm, 0.);
        assert_eq!(p.bars[0].kerf_total_mm, 3.);
        // Every bar's pieces, kerfs and offcut make up its length.
        let p = plan(
            Some(4.),
            [1234.5, 812., 2999., 401., 5000., 1700., 1700., 333.3]
                .iter()
                .enumerate()
                .map(|(i, l)| piece(&format!("M{}", i + 1), *l))
                .collect(),
        );
        for b in &p.bars {
            let pieces: f64 = b.pieces.iter().map(|p| p.length_mm).sum();
            assert!((pieces + b.kerf_total_mm + b.offcut_mm - 6000.).abs() < 1e-9);
            assert!(b.kerf_total_mm >= 4. * (b.pieces.len() as f64 - 1.));
        }
        assert!(p.bars.len() >= p.lower_bound_bars);
    }

    #[test]
    fn plans_read_by_mark_and_report_pieces_that_do_not_fit() {
        let p = plan(
            Some(3.),
            vec![
                piece("A", 1500.),
                piece("B", 900.),
                piece("A", 1500.),
                piece("C", 6500.),
            ],
        );
        assert_eq!(p.too_long.len(), 1);
        assert_eq!(p.too_long[0].mark, "C");
        assert_eq!(p.bars.len(), 1);
        assert_eq!(p.bars[0].summary(), "A×2 + B");
        assert_eq!(
            p.summary(),
            format!(
                "1 bar of 6000 mm: bar 1 = A×2 + B, offcut {} mm",
                6000. - 3900. - 9.
            )
        );
        // Placement does not depend on input order.
        let q = plan(
            Some(3.),
            vec![
                piece("C", 6500.),
                piece("A", 1500.),
                piece("A", 1500.),
                piece("B", 900.),
            ],
        );
        assert_eq!(q.summary(), p.summary());
    }
}
