//! Source chapter associations, including the reviewed missing C3 hub spots.
use super::*;
pub(super) fn war(master: &Value, q: i64) -> Result<Option<i64>> {
    let Some(quest) = rows(master, "mstQuest")?.iter().find(|r| r["id"] == q) else {
        return Ok(None);
    };
    let spot = quest["spotId"].as_i64().context("quest spot identity")?;
    if let Some(row) = master["mstSpot"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|r| r["id"] == spot)
    {
        return Ok(Some(row["warId"].as_i64().context("quest spot war")?));
    }
    if (1050001..=1050010).contains(&spot) {
        let grand: BTreeSet<_> = master["mstWar"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|r| r["parentWarId"] == 8395)
            .filter_map(|r| r["id"].as_i64())
            .collect();
        if let Some(war) = master["mstBlankEarthSpot"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|r| r["id"] == spot)
            .filter_map(|r| r["warId"].as_i64())
            .rfind(|id| grand.contains(id))
        {
            return Ok(Some(war));
        }
    }
    let binding = match q {
        4000327 => (1040301, 403, 403),
        4000600 => (1040111, 406, 406),
        4000703 => (1040705, 407, 407),
        4000704 => (1040703, 407, 407),
        93040101 => (1040101, 401, 401),
        93040102 => (1040102, 401, 401),
        93040103 => (1040103, 401, 401),
        93040104 => (1040104, 401, 401),
        93040105 => (1040105, 401, 401),
        93040150 => (1040101, 401, 401),
        93040151 => (1040102, 401, 401),
        93040152 => (1040105, 401, 401),
        94086401 | 94086402 => (1040106, 0, 401),
        94086601 | 94086650 => (1040107, 866, 401),
        94086602 => (1040108, 866, 401),
        94089601 | 94089650 => (1040193, 896, 401),
        94089602 => (1040185, 896, 401),
        94090701 | 94090750 => (1040192, 907, 401),
        94090702 => (1040175, 907, 401),
        94093201 | 94093202 | 94093250 => (1040106, 932, 401),
        94094401 | 94094402 => (1040109, 0, 401),
        94095301 | 94095350 => (1040103, 953, 401),
        94095302 => (1040187, 953, 401),
        94100501 => (1040183, 1005, 401),
        94100502 => (1040176, 1005, 401),
        94137201 => (1040200, 1372, 401),
        94137202 => (1040200, 1372, 401),
        94141901..=94141906 => (1040182, 0, 401),
        94146201 | 94146202 => (1040110, 0, 401),
        _ => return Ok(None),
    };
    ensure!(
        spot == binding.0 && quest["chapterId"] == binding.1,
        "missing C3 spot source declaration changed"
    );
    ensure!(
        master["mstWar"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|r| r["id"] == binding.2)
            .count()
            == 1,
        "missing C3 chapter absent or ambiguous"
    );
    Ok(Some(binding.2))
}
