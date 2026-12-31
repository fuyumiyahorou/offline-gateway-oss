use super::{Family, gate};
use anyhow::{Result, ensure};

#[derive(Debug, PartialEq, Eq)]
pub struct YearMenu {
    pub year: u16,
    pub banner_id: u32,
    pub families: Vec<i64>,
}

#[derive(Debug)]
pub struct HistoryMenu {
    pub banner_id: u32,
    pub years: [YearMenu; 12],
}

const FIRST: u16 = 2015;
const LAST: u16 = 2026;
const YEAR_BASE: u32 = 19_000_000;
const _: () = assert!(LAST - FIRST + 1 == 12 && YEAR_BASE + LAST as u32 <= i32::MAX as u32);

/// Banner IDs are local category IDs, never event IDs. Keep empty years visible.
pub fn navigation(families: &[Family]) -> Result<HistoryMenu> {
    let mut groups = gate(families)?;
    ensure!(
        groups.keys().all(|year| *year <= LAST),
        "missing year banner"
    );
    Ok(HistoryMenu {
        banner_id: 17_500_002,
        years: std::array::from_fn(|index| {
            let year = FIRST + index as u16;
            let mut families = groups.remove(&year).unwrap_or_default();
            families.sort_unstable();
            YearMenu {
                year,
                banner_id: YEAR_BASE + u32::from(year),
                families,
            }
        }),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn family(id: i64, year: u16) -> Family {
        Family {
            id,
            year,
            events: [id].into(),
            quests: [1].into(),
        }
    }

    #[test]
    fn history_year_banners() -> Result<()> {
        let menu = navigation(&[family(3, 2015), family(1, 2026), family(2, 2015)])?;
        assert_eq!(menu.banner_id, 17_500_002);
        let mut ids = BTreeSet::from([menu.banner_id]);
        for (year, item) in (2015..=2026).zip(menu.years) {
            assert_eq!(year, item.year);
            assert_eq!(item.banner_id, 19_000_000 + u32::from(year));
            assert!(ids.insert(item.banner_id));
            assert_eq!(
                item.families,
                match year {
                    2015 => vec![2, 3],
                    2026 => vec![1],
                    _ => vec![],
                }
            );
        }
        for year in [2014, 2027] {
            assert!(navigation(&[family(1, year)]).is_err());
        }
        assert!(navigation(&[family(1, 2015), family(1, 2016)]).is_err());
        Ok(())
    }
}
