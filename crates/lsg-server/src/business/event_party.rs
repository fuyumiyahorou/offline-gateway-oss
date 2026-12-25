//! Native event-deck decoder and owned chapter save proposal.
use super::*;
pub(super) mod history;
pub(super) mod mixed;
pub const ROUTES: &[&str] = &["/eventDeck/setup"];
pub(super) struct Request {
    pub key: (i64, i64),
    pub(super) event: i64,
    pub(super) deck: Value,
}
struct Decoder<'a> {
    bytes: &'a [u8],
    at: usize,
}
impl<'a> Decoder<'a> {
    fn take(&mut self, size: usize) -> Result<&'a [u8]> {
        let end = self
            .at
            .checked_add(size)
            .context("event-deck input length")?;
        let bytes = self
            .bytes
            .get(self.at..end)
            .context("truncated event-deck MessagePack")?;
        self.at = end;
        Ok(bytes)
    }
    fn length(&mut self, size: usize) -> Result<usize> {
        Ok(self
            .take(size)?
            .iter()
            .fold(0usize, |n, b| (n << 8) | usize::from(*b)))
    }
    fn string(&mut self, marker: u8) -> Result<&'a [u8]> {
        let length = match marker {
            0xa0..=0xbf => usize::from(marker & 31),
            0xd9 => self.length(1)?,
            0xda => self.length(2)?,
            0xdb => self.length(4)?,
            _ => bail!("event-deck map keys must be strings"),
        };
        ensure!(length <= 4096, "event-deck string limit");
        let bytes = self.take(length)?;
        std::str::from_utf8(bytes).context("event-deck UTF-8 string")?;
        Ok(bytes)
    }
    fn array(&mut self, size: usize, depth: usize) -> Result<()> {
        ensure!(size <= 256, "event-deck array limit");
        for _ in 0..size {
            self.value(depth + 1)?;
        }
        Ok(())
    }
    fn map(&mut self, size: usize, depth: usize) -> Result<()> {
        ensure!(size <= 128, "event-deck map limit");
        let mut keys = BTreeSet::new();
        for _ in 0..size {
            let marker = self.take(1)?[0];
            ensure!(
                keys.insert(self.string(marker)?),
                "duplicate event-deck map key"
            );
            self.value(depth + 1)?;
        }
        Ok(())
    }
    fn value(&mut self, depth: usize) -> Result<()> {
        // The native ordinary schema is at most five levels deep.
        ensure!(depth <= 32, "event-deck nesting limit");
        let marker = self.take(1)?[0];
        match marker {
            0x00..=0x7f | 0xc0 | 0xc2 | 0xc3 | 0xe0..=0xff => {}
            0x80..=0x8f => self.map(usize::from(marker & 15), depth)?,
            0x90..=0x9f => self.array(usize::from(marker & 15), depth)?,
            0xa0..=0xbf | 0xd9..=0xdb => {
                self.string(marker)?;
            }
            0xcc | 0xd0 => {
                self.take(1)?;
            }
            0xcd | 0xd1 => {
                self.take(2)?;
            }
            0xce | 0xd2 => {
                self.take(4)?;
            }
            0xcf | 0xd3 => {
                self.take(8)?;
            }
            0xca => {
                let bytes: [u8; 4] = self.take(4)?.try_into()?;
                ensure!(
                    f32::from_be_bytes(bytes).is_finite(),
                    "nonfinite event-deck value"
                );
            }
            0xcb => {
                let bytes: [u8; 8] = self.take(8)?.try_into()?;
                ensure!(
                    f64::from_be_bytes(bytes).is_finite(),
                    "nonfinite event-deck value"
                );
            }
            0xdc | 0xdd => {
                let size = self.length(if marker == 0xdc { 2 } else { 4 })?;
                self.array(size, depth)?;
            }
            0xde | 0xdf => {
                let size = self.length(if marker == 0xde { 2 } else { 4 })?;
                self.map(size, depth)?;
            }
            _ => bail!("binary/extension values are outside the ordinary event-deck schema"),
        }
        Ok(())
    }
}
fn unpack(value: &str) -> Result<Value> {
    ensure!(
        !value.is_empty() && value.len() <= 131072,
        "event-deck encoded size"
    );
    let bytes = STANDARD.decode(value).context("event-deck base64")?;
    let mut decoder = Decoder {
        bytes: &bytes,
        at: 0,
    };
    decoder.value(0)?;
    ensure!(decoder.at == bytes.len(), "trailing event-deck MessagePack");
    lsg_crypto_codec::msgpack_decode(&bytes)
}
fn integer(row: &Value, key: &str) -> Result<i64> {
    row[key]
        .as_i64()
        .with_context(|| format!("event-deck integer {key}"))
}
fn wave_deck(q: i64) -> Option<i64> {
    match q {
        94086401 | 94086402 | 94094401 | 94094402 | 94141901 | 94146201 | 94146202 => Some(70),
        94141902 => Some(94141901),
        94141903 => Some(94141902),
        94141904 | 94141906 => Some(94141903),
        _ => None,
    }
}

pub(super) fn president(q: i64) -> bool {
    wave_deck(q).is_some()
}

// Wave ids refer to native slot identities. Positions start at one in each trio.
pub(super) fn wave_layout(deck: &Value, combat: bool) -> Result<()> {
    let waves = rows(deck, "waveSvts")?;
    let slots = rows(deck, "svts")?;
    ensure!(
        waves.len() == 10 && slots.len() == 30,
        "president formation size"
    );
    let mut used = BTreeSet::new();
    for (i, wave) in waves.iter().enumerate() {
        let links = rows(wave, "uniqueIds")?;
        ensure!(
            wave.as_object().is_some_and(|o| o.len() == 2)
                && wave["wave"] == json!(i + 1)
                && links.len() == 3,
            "native wave coordinates"
        );
        let mut occupied = false;
        for (j, link) in links.iter().enumerate() {
            let k = i * 3 + j;
            let slot = &slots[k];
            ensure!(
                *link == json!(k + 1)
                    && slot["id"] == *link
                    && slot["initPos"] == json!(j + 1)
                    && (!combat || slot["uniqueId"] == *link)
                    && slot["isFollowerSvt"] == false
                    && slot["npcFollowerSvtId"] == 0,
                "wave slot identity"
            );
            let uid = integer(slot, "userSvtId")?;
            occupied |= uid > 0;
            for id in std::iter::once(uid).chain(
                rows(slot, "userSvtEquipIds")?
                    .iter()
                    .map(|v| v.as_i64().unwrap_or(-1)),
            ) {
                ensure!(id == 0 || id > 0 && used.insert(id), "repeated wave card");
            }
        }
        ensure!(!combat || occupied, "empty wave");
    }
    Ok(())
}

fn wave_carriers(tables: &Value, deck: &Value) -> Result<Vec<Value>> {
    wave_layout(deck, false)?;
    let owned: BTreeMap<_, _> = rows(tables, "userSvt")?
        .iter()
        .map(|r| Ok((integer(r, "id")?, integer(r, "svtId")?)))
        .collect::<Result<_>>()?;
    let mut groups = Vec::new();
    for trio in rows(deck, "svts")?.as_chunks::<3>().0 {
        let mut slots = trio.to_vec();
        for slot in &mut slots {
            let id = integer(slot, "userSvtId")?;
            let ce = rows(slot, "userSvtEquipIds")?
                .first()
                .and_then(Value::as_i64)
                .unwrap_or(0);
            ensure!(
                slot["svtId"] == 0 || owned.get(&id) == slot["svtId"].as_i64().as_ref() && id > 0,
                "wave servant definition"
            );
            for sid in rows(slot, "svtEquipIds")? {
                ensure!(
                    *sid == 0 || ce > 0 && owned.get(&ce) == sid.as_i64().as_ref(),
                    "wave CE definition"
                );
            }
            slot["svtId"] = json!(0);
            slot["svtEquipIds"] = json!([]);
            slot["id"] = slot["initPos"].clone();
        }
        for pos in 4..=6 {
            slots.push(json!({"id":pos,"initPos":pos,"userSvtId":0,"svtId":0,"userSvtEquipIds":[],"svtEquipIds":[],"isFollowerSvt":false,"npcFollowerSvtId":0,"equipTarget2SkillChange":0}));
        }
        groups.push(json!({"svts":slots,"userEquipId":deck["userEquipId"],"waveSvts":[]}));
    }
    Ok(groups)
}

fn validate_slots(deck: &Value, multi: bool) -> Result<()> {
    let object = deck.as_object().context("event-deck object")?;
    ensure!(
        object.len() == 3
            && ["svts", "userEquipId", "waveSvts"]
                .iter()
                .all(|k| object.contains_key(k)),
        "event-deck schema"
    );
    ensure!(
        integer(deck, "userEquipId")? >= 0 && (multi || deck["waveSvts"] == json!([])),
        "ordinary event-deck equipment/waves"
    );
    let slots = rows(deck, "svts")?;
    ensure!(
        slots.len() == if multi { 30 } else { 6 },
        "native event-deck slot count"
    );
    let keys = [
        "id",
        "initPos",
        "userSvtId",
        "svtId",
        "userSvtEquipIds",
        "svtEquipIds",
        "isFollowerSvt",
        "npcFollowerSvtId",
        "equipTarget2SkillChange",
    ];
    for slot in slots {
        let object = slot.as_object().context("event-deck slot")?;
        ensure!(
            object.len() == keys.len() + usize::from(object.contains_key("followerType"))
                && keys.iter().all(|k| object.contains_key(k)),
            "event-deck slot schema"
        );
        ensure!(
            slot["isFollowerSvt"].is_boolean()
                && slot
                    .get("followerType")
                    .is_none_or(|v| v.as_i64() == Some(-1)
                        || slot["npcFollowerSvtId"].as_i64().is_some_and(|id| id > 0)
                            && matches!(v.as_i64(), Some(0 | 3 | 4))),
            "event-deck follower fields"
        );
        for key in [
            "id",
            "initPos",
            "userSvtId",
            "svtId",
            "npcFollowerSvtId",
            "equipTarget2SkillChange",
        ] {
            ensure!(integer(slot, key)? >= 0, "nonnegative event-deck reference");
        }
        for key in ["userSvtEquipIds", "svtEquipIds"] {
            let values = rows(slot, key)?;
            ensure!(
                values.len() <= 1 && values.iter().all(|v| v.as_i64().is_some_and(|n| n >= 0)),
                "event-deck equipment references"
            );
        }
    }
    Ok(())
}
pub(super) fn decode(fields: &Fields) -> Result<Request> {
    let business = [
        "deckInfo",
        "grandSvtInfo",
        "restartWave",
        "eventId",
        "questId",
        "phase",
    ];
    let transport = [
        "userId",
        "authKey",
        "appVer",
        "dateVer",
        "lastAccessTime",
        "verCode",
        "idempotencyKey",
        "dataVer",
        "authCode",
    ];
    ensure!(
        business.iter().all(|k| fields.contains_key(k))
            && fields
                .keys()
                .all(|k| business.contains(&k.as_str()) || transport.contains(&k.as_str())),
        "exact native event-deck fields required"
    );
    let int = |key: &str| {
        fields
            .get(key)
            .and_then(Value::as_i64)
            .context("integer event-deck coordinate")
    };
    let key = (int("questId")?, int("phase")?);
    let event = int("eventId")?;
    ensure!(
        key.0 > 0 && key.1 > 0 && event >= 0 && int("restartWave")? == 0,
        "event-deck coordinates/wave"
    );
    let deck = unpack(text(fields, "deckInfo")?)?;
    let grand = unpack(text(fields, "grandSvtInfo")?)?;
    ensure!(
        grand.is_null() || grand == json!([]),
        "grand configuration needs its domain adapter"
    );
    let multi = !rows(&deck, "waveSvts")?.is_empty();
    validate_slots(&deck, multi)?;
    if multi {
        ensure!(event == 0 && president(key.0), "unsupported wave formation");
        wave_layout(&deck, false)?;
    }
    Ok(Request { key, event, deck })
}
pub(super) fn save(
    master: &Value,
    tables: &mut Value,
    request: &Request,
    binding: &Value,
    stage: &Value,
) -> Result<Value> {
    ensure!(
        stage["completed"] == true
            && stage["signed_up"] == true
            && rows(tables, "battle")?.is_empty(),
        "chapter formation requires idle completed teaching"
    );
    let event = chapter_party::event(master, request.key.0)?
        .context("event-deck target needs its chapter adapter")?;
    ensure!(
        event == request.event
            && binding["quest_id"] == request.key.0
            && binding["phase"] == request.key.1
            && binding["initial_deck_no"] == 0,
        "chapter event/binding differs"
    );
    let deck_no = integer(binding, "requested_deck_no")?;
    save_owned(
        master,
        tables,
        request,
        deck_no,
        &request.deck,
        false,
        false,
    )
}
pub(super) struct Submitted {
    pub position: i64,
    pub wrapper: Value,
    pub mixed: bool,
}

/// A saved phase can require a second follower while forbidding ordinary
/// support. Both actors must already be in the source-pinned battle. Never
/// synthesize an actor, substitute a guest, or bypass the frozen party hash.
pub(super) fn phase_pair(
    master: &Value,
    key: (i64, i64),
    submitted: &Submitted,
    battle: &Value,
) -> Result<bool> {
    let mut ids = BTreeSet::new();
    let mut saved = false;
    for slot in rows(&battle["battleInfo"]["myDeck"], "svts")?
        .iter()
        .filter(|s| s["isFollowerSvt"] == true)
    {
        let id = integer(slot, "npcSvtId")?;
        if id <= 0 || slot["npcFollowerSvtId"] != id || !ids.insert(id) {
            return Ok(false);
        }
        if submitted.wrapper["leaderSvtId"] == id {
            saved = slot["initPos"] == submitted.position;
        }
        if !rows(master, "npcFollower")?
            .iter()
            .any(|w| w["questId"] == key.0 && w["questPhase"] == key.1 && w["leaderSvtId"] == id)
            || !rows(master, "npcSvtFollower")?
                .iter()
                .any(|a| a["id"] == id)
        {
            return Ok(false);
        }
    }
    Ok(saved && ids.len() == 2)
}

pub(super) fn submitted(
    master: &Value,
    key: (i64, i64),
    script: &Value,
    deck: &Value,
) -> Result<Option<Submitted>> {
    if mixed::applies(master, key)? {
        return Ok(None);
    }
    let slots = rows(deck, "svts")?;
    // Indexed guests have their own source-bound slots. They do not
    // occupy the single submitted-support role.
    let indexed = indexed_guests(master, key, deck)?;
    if !indexed.is_empty() {
        ensure!(
            slots
                .iter()
                .filter(|s| s["npcFollowerSvtId"].as_i64().is_some_and(|v| v != 0))
                .all(|s| indexed
                    .iter()
                    .any(|w| w["leaderSvtId"] == s["npcFollowerSvtId"])),
            "indexed and unbound NPC hints cannot be mixed"
        );
        return Ok(None);
    }
    let mut hints = slots
        .iter()
        .filter(|s| s["npcFollowerSvtId"].as_i64().is_some_and(|v| v != 0));
    let Some(slot) = hints.next() else {
        return Ok(None);
    };
    let wrappers: Vec<_> = rows(master, "npcFollower")?
        .iter()
        .filter(|r| r["questId"] == key.0 && r["questPhase"] == key.1)
        .collect();
    if wrappers
        .iter()
        .any(|r| r["flag"].as_i64().is_some_and(|v| v & 4 != 0))
    {
        return Ok(None);
    }
    ensure!(
        hints.next().is_none()
            && script["useEventDeckNo"].as_i64().is_some_and(|v| v > 0)
            && ["singleForceSvtId", "isUseGrandBoard"]
                .iter()
                .all(|k| script.get(*k).is_none_or(|v| *v == 0)),
        "invalid submitted NPC phase"
    );
    let leader = &slot["npcFollowerSvtId"];
    let mut choices = wrappers
        .into_iter()
        .filter(|r| r["flag"] == 2 && r["leaderSvtId"] == *leader);
    let wrapper = choices
        .next()
        .context("submitted NPC absent from source phase")?;
    let mut definitions = rows(master, "npcSvtFollower")?
        .iter()
        .filter(|r| r["id"] == *leader);
    let definition = definitions.next().context("submitted NPC definition")?;
    let kind = if integer(definition, "flag")? & 4 != 0 {
        4
    } else {
        3
    };
    let empty = |s: &Value, k: &str| {
        s[k].as_array()
            .is_some_and(|a| a.len() <= 1 && a.iter().all(|v| *v == 0))
    };
    let pos = integer(slot, "id")?;
    ensure!(
        choices.next().is_none()
            && definitions.next().is_none()
            && (1..=6).contains(&pos)
            && slot["initPos"] == pos
            && slot["isFollowerSvt"] == true
            && slot["userSvtId"] == 0
            && slot["equipTarget2SkillChange"] == 0
            && empty(slot, "userSvtEquipIds")
            && (slot["svtId"] == 0 || slot["svtId"] == definition["svtId"])
            && (empty(slot, "svtEquipIds") || slot["svtEquipIds"] == wrapper["svtEquipIds"])
            && slot
                .get("followerType")
                .is_none_or(|v| *v == -1 || *v == 0 || *v == kind),
        "submitted NPC identity differs"
    );
    let mut ordinary = slots
        .iter()
        .filter(|s| s["isFollowerSvt"] == true && s["npcFollowerSvtId"] == 0);
    let mixed = if let Some(other) = ordinary.next() {
        ensure!(
            ordinary.next().is_none()
                && other["userSvtId"] == 0
                && other["svtId"] == 0
                && empty(other, "userSvtEquipIds")
                && empty(other, "svtEquipIds")
                && other["equipTarget2SkillChange"] == 0,
            "invalid second support placeholder"
        );
        true
    } else {
        false
    };
    Ok(Some(Submitted {
        position: pos,
        wrapper: wrapper.clone(),
        mixed,
    }))
}

pub(super) fn save_post(
    master: &Value,
    tables: &mut Value,
    request: &Request,
    model: &battle_extended::Model,
    at: i64,
) -> Result<Value> {
    let (q, p) = request.key;
    let scope = integer(&tables["userGame"][0], "userId")?;
    for name in ["userSvt", "userEquip", "userDeck", "userEventDeck"] {
        ensure!(
            rows(tables, name)?.iter().all(|r| r["userId"] == scope),
            "foreign event party source"
        );
    }
    let quest = rows(master, "mstQuest")?
        .iter()
        .find(|r| r["id"] == q)
        .context("event party quest")?;
    let phase = rows(master, "mstQuestPhase")?
        .iter()
        .find(|r| r["questId"] == q && r["phase"] == p)
        .context("event party phase")?;
    let script = &phase["script"];
    let servant = model.group()? == "servant";
    let flag = integer(&model.core.ap, "effective_AP_flag")?;
    ensure!(
        model.key()? == request.key && request.event == battle_extended::event(master, q)?,
        "event formation owner"
    );
    if servant {
        ensure!(
            script["isUseGrandBoard"].as_i64().unwrap_or(0) == 0
                && (flag & ((1 << 20) | (1 << 24)) != 0
                    || ["useEventDeckNo", "initEventDeckNo"]
                        .iter()
                        .any(|k| script[*k].as_i64().is_some_and(|v| v > 0))),
            "servant event phase"
        );
    } else {
        ensure!(
            (quest["type"] == 1
                || quest["type"] == 2
                || quest["type"] == 5
                    && (quest["afterClear"] == 1
                        || (quest["afterClear"] == 3 && historical::family(master, q).is_some())))
                && (integer(&model.core.ap, "effective_AP_flag")? & (1 << 24) != 0
                    || script["useEventDeckNo"].as_i64().is_some_and(|v| v != 0)),
            "post-Russia party target is not a personal event deck"
        );
    }
    let infinite = &script["isInfinityCost"];
    ensure!(
        infinite.is_null() || infinite == 0 || infinite == 1,
        "unsupported phase cost declaration"
    );
    let deck_no = integer(model.core.binding(), "requested_deck_no")?;
    if !rows(&request.deck, "waveSvts")?.is_empty() {
        ensure!(
            historical::family(master, q).is_some()
                && president(q)
                && script["waveSetup"] == 1
                && script["useEventDeckNo"] == deck_no
                && wave_deck(q) == Some(deck_no),
            "unbound president deck"
        );
        let mut carrier = rows(tables, "userDeck")?
            .iter()
            .find(|d| d["id"] == tables["userGame"][0]["activeDeckId"])
            .context("wave validation carrier")?
            .clone();
        for group in wave_carriers(tables, &request.deck)? {
            carrier["deckInfo"] = group;
            account::validate_event_carrier(master, tables, &carrier, true, false)?;
        }
        return store_owned(tables, request, deck_no, scope);
    }
    if mixed::applies(master, request.key)? {
        let party = mixed::resolve(master, tables, request.key, &request.deck, at)?;
        return save_owned(
            master,
            tables,
            request,
            deck_no,
            &party.deck,
            party.has_npcs(),
            infinite == 1,
        );
    }
    let mut normalized = Request {
        key: request.key,
        event: request.event,
        deck: request.deck.clone(),
    };
    let submitted = if servant {
        submitted(master, request.key, script, &request.deck)?
    } else {
        None
    };
    if let Some(actor) = &submitted {
        let slot = rows_mut(&mut normalized.deck, "svts")?
            .iter_mut()
            .find(|s| s["id"] == actor.position)
            .context("submitted NPC position")?;
        slot["svtId"] = json!(0);
        slot["svtEquipIds"] = json!([]);
    }
    let mut shadow = normalized.deck.clone();
    let mut positions = BTreeSet::new();
    let wrappers: Vec<_> = rows(master, "npcFollower")?
        .iter()
        .filter(|r| {
            r["questId"] == q
                && r["questPhase"] == p
                && r["flag"].as_i64().is_some_and(|v| v & 4 != 0)
        })
        .chain(indexed_guests(master, request.key, &request.deck)?)
        .chain(submitted.iter().map(|v| &v.wrapper))
        .collect();
    let automatic = wrappers.len() == 1 && single_npc(&model.source["formation"]);
    for wrapper in wrappers {
        ensure!(
            script["isUseGrandBoard"].as_i64().unwrap_or(0) == 0,
            "combined Grand and fixed slots"
        );
        let position = if let Some(actor) = &submitted {
            actor.position
        } else {
            fixed_position(wrapper, &request.deck, automatic)?
        };
        ensure!(positions.insert(position), "duplicate source NPC position");
        for (deck, saved) in [(&mut normalized.deck, true), (&mut shadow, false)] {
            let slot = rows_mut(deck, "svts")?
                .iter_mut()
                .find(|s| s["initPos"] == position)
                .context("missing fixed position")?;
            ensure!(
                slot["id"] == position
                    && slot["userSvtId"] == 0
                    && slot["svtId"] == 0
                    && slot["equipTarget2SkillChange"] == 0
                    && rows(slot, "userSvtEquipIds")?.iter().all(|i| *i == 0)
                    && (slot["npcFollowerSvtId"] == 0
                        || slot["npcFollowerSvtId"] == wrapper["leaderSvtId"])
                    && (slot["svtEquipIds"] == json!([])
                        || slot["svtEquipIds"] == wrapper["svtEquipIds"]),
                "fixed position conflicts with submitted party"
            );
            slot["isFollowerSvt"] = json!(saved);
            slot["npcFollowerSvtId"] = if saved {
                wrapper["leaderSvtId"].clone()
            } else {
                json!(0)
            };
            slot["svtEquipIds"] = json!([]);
            if !saved {
                slot["userSvtEquipIds"] = json!([]);
            }
            slot.as_object_mut()
                .context("fixed slot")?
                .remove("followerType");
        }
    }
    save_owned(
        master,
        tables,
        &normalized,
        deck_no,
        &shadow,
        !positions.is_empty(),
        infinite == 1,
    )
}
pub(super) fn single_npc(formation: &Value) -> bool {
    formation["definitions"].as_array().is_some_and(|defs| {
        matches!(defs.as_slice(), [d] if d["type"] == 10 && d["rangeType"] == 1
            && d["targetVals"] == json!([1]) && d["targetVals2"] == json!([]))
    })
}

// A source phase may bind a selectable NPC to a scripted slot
// without marking it mandatory. Only accept an explicit matching submission.
pub(super) fn indexed_guests<'a>(
    master: &'a Value,
    (q, p): (i64, i64),
    deck: &Value,
) -> Result<Vec<&'a Value>> {
    let mut guests = Vec::new();
    for w in rows(master, "npcFollower")?
        .iter()
        .filter(|w| w["questId"] == q && w["questPhase"] == p && w["flag"] == 0)
    {
        if !rows(deck, "svts")?
            .iter()
            .any(|s| s["npcFollowerSvtId"] == w["leaderSvtId"])
        {
            continue;
        }
        let script = battle_npc::script(&w["npcScript"])?;
        let explicit = matches!((q, p), (3000403, 1 | 2) | (3000505, 3)) && script == json!({});
        if explicit
            || script["eventDeckIndex"].as_i64().is_some_and(|pos| {
                (1..=6).contains(&pos)
                    && deck["svts"].as_array().is_some_and(|slots| {
                        slots
                            .iter()
                            .any(|s| s["id"] == pos && s["npcFollowerSvtId"] == w["leaderSvtId"])
                    })
            })
        {
            guests.push(w);
        }
    }
    Ok(guests)
}

pub(super) fn fixed_position(wrapper: &Value, deck: &Value, automatic: bool) -> Result<i64> {
    let script = battle_npc::script(&wrapper["npcScript"])?;
    let pos = script["eventDeckIndex"].as_i64().unwrap_or(0);
    if pos != 0 {
        ensure!((1..=6).contains(&pos), "fixed party index");
        return Ok(pos);
    }
    let slots = rows(deck, "svts")?;
    ensure!(
        script == json!({})
            && ((automatic && slots.iter().all(|s| s["userSvtId"] == 0))
                || (wrapper["flag"] == 0
                    && slots
                        .iter()
                        .any(|s| s["npcFollowerSvtId"] == wrapper["leaderSvtId"]))),
        "automatic NPC cannot replace owned actors"
    );
    let mut selected = slots
        .iter()
        .filter(|s| s["npcFollowerSvtId"] == wrapper["leaderSvtId"]);
    if let Some(slot) = selected.next() {
        let pos = integer(slot, "initPos")?;
        ensure!(
            selected.next().is_none() && slot["id"] == pos && (1..=3).contains(&pos),
            "automatic NPC requires one submitted front position"
        );
        Ok(pos)
    } else {
        ensure!(
            slots
                .iter()
                .all(|s| s["npcFollowerSvtId"] == 0 && s["isFollowerSvt"] == false),
            "automatic NPC conflicts with support"
        );
        Ok(1)
    }
}
fn save_owned(
    master: &Value,
    tables: &mut Value,
    request: &Request,
    deck_no: i64,
    shadow: &Value,
    allow_empty: bool,
    infinite: bool,
) -> Result<Value> {
    ensure!(
        deck_no > 0,
        "explicit positive chapter deck number required"
    );
    let games = rows(tables, "userGame")?;
    ensure!(games.len() == 1, "one chapter formation owner required");
    let game = &games[0];
    let scope = integer(game, "userId")?;
    ensure!(scope > 0, "positive chapter formation owner required");
    let active: Vec<_> = rows(tables, "userDeck")?
        .iter()
        .filter(|r| r["id"] == game["activeDeckId"])
        .collect();
    ensure!(
        active.len() == 1,
        "unique ordinary validation carrier required"
    );
    let mut carrier = active[0].clone();
    carrier["deckInfo"] = shadow.clone();
    account::validate_event_carrier(master, tables, &carrier, allow_empty, infinite)?;
    store_owned(tables, request, deck_no, scope)
}
fn store_owned(tables: &mut Value, request: &Request, deck_no: i64, scope: i64) -> Result<Value> {
    let event = request.event;
    let mut identities = BTreeSet::new();
    for row in rows(tables, "userEventDeck")? {
        ensure!(
            row["userId"] == scope
                && identities.insert((
                    integer(row, "userId")?,
                    integer(row, "eventId")?,
                    integer(row, "deckNo")?
                )),
            "duplicate or foreign saved chapter formation"
        );
    }
    let row = json!({"userId":scope,"eventId":event,"deckNo":deck_no,"deckInfo":request.deck});
    let saved = rows_mut(tables, "userEventDeck")?;
    saved.retain(|r| !(r["eventId"] == event && r["deckNo"] == deck_no));
    saved.push(row);
    Ok(json!({}))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn indexed_support_requires_an_exact_phase_slot_and_leader() -> Result<()> {
        let m = json!({"npcFollower":[{"questId":9,"questPhase":1,"flag":0,"leaderSvtId":91,"npcScript":"{\"eventDeckIndex\":2}"}]});
        let mut d = json!({"svts":[{"id":2,"npcFollowerSvtId":91}]});
        assert_eq!(super::indexed_guests(&m, (9, 1), &d)?.len(), 1);
        assert!(super::indexed_guests(&m, (9, 2), &d)?.is_empty());
        d["svts"][0]["id"] = json!(1);
        assert!(super::indexed_guests(&m, (9, 1), &d)?.is_empty());
        d["svts"][0]["id"] = json!(2);
        d["svts"][0]["npcFollowerSvtId"] = json!(92);
        assert!(super::indexed_guests(&m, (9, 1), &d)?.is_empty());
        Ok(())
    }

    #[test]
    fn submitted_guests_need_a_permitted_phase_and_unique_front_slot() -> Result<()> {
        let mut m = json!({"npcFollower":[{"questId":3000505,"questPhase":3,"flag":0,"leaderSvtId":98,"npcScript":"{}"}]});
        let mut d = json!({"svts":[{"id":2,"initPos":2,"npcFollowerSvtId":98,"userSvtId":0}]});
        let guests = super::indexed_guests(&m, (3000505, 3), &d)?;
        assert_eq!(guests.len(), 1);
        assert_eq!(super::fixed_position(guests[0], &d, false)?, 2);
        d["svts"][0]["initPos"] = json!(4);
        assert!(super::fixed_position(guests[0], &d, false).is_err());
        m["npcFollower"][0]["questPhase"] = json!(4);
        assert!(super::indexed_guests(&m, (3000505, 4), &d)?.is_empty());
        Ok(())
    }

    #[test]
    fn wave_decks_are_bound_to_their_source() {
        assert_eq!(super::wave_deck(94141901), Some(70));
        assert_eq!(super::wave_deck(94141902), Some(94141901));
        assert_eq!(super::wave_deck(94141903), Some(94141902));
        assert_eq!(super::wave_deck(94141904), Some(94141903));
        assert_eq!(super::wave_deck(94141906), Some(94141903));
        assert_eq!(super::wave_deck(94141905), None);
    }

    #[test]
    fn president_wave_coordinates_are_not_ordinary_decks() -> Result<()> {
        let mut input = fields();
        let mut deck = unpack(text(&input, "deckInfo")?)?;
        let mut member = deck["svts"][0].clone();
        deck["svts"] = json!([]);
        for wave in 0..10 {
            let first = wave * 3 + 1;
            rows_mut(&mut deck, "waveSvts")?
                .push(json!({"wave":wave+1,"uniqueIds":[first,first+1,first+2]}));
            for pos in 0..3 {
                member["id"] = json!(first + pos);
                member["initPos"] = json!(pos + 1);
                member["userSvtId"] = json!(100 + first + pos);
                rows_mut(&mut deck, "svts")?.push(member.clone());
            }
        }
        input.insert("deckInfo".into(), json!(packed(&deck)));
        assert!(decode(&input).is_err());
        input.insert("questId".into(), json!(94094401));
        input.insert("eventId".into(), json!(0));
        input.insert("phase".into(), json!(2));
        decode(&input)?;
        for (path, value) in [("userSvtId", 101), ("id", 1), ("initPos", 2)] {
            let mut invalid = deck.clone();
            invalid["svts"][29][path] = json!(value);
            assert!(wave_layout(&invalid, false).is_err());
        }
        deck["waveSvts"][9]["uniqueIds"][1] = json!(1);
        assert!(wave_layout(&deck, false).is_err());
        Ok(())
    }
    fn packed(value: &Value) -> String {
        STANDARD.encode(lsg_crypto_codec::msgpack_encode(value).unwrap())
    }
    fn fields() -> Fields {
        let slots: Vec<_> = (1..=6).map(|id|json!({"id":id,"initPos":id,"userSvtId":if id==1{11}else{0},"svtId":0,"userSvtEquipIds":[],"svtEquipIds":[],"isFollowerSvt":false,"npcFollowerSvtId":0,"equipTarget2SkillChange":0})).collect();
        json!({"questId":2000101,"phase":1,"eventId":80044,"restartWave":0,"deckInfo":packed(&json!({"svts":slots,"userEquipId":1,"waveSvts":[]})),"grandSvtInfo":packed(&Value::Null)}).as_object().unwrap().clone()
    }
    #[test]
    fn submitted_npc_is_bound_to_phase_and_cannot_replace_owned_members() -> Result<()> {
        let master = json!({"npcFollower":[{"questId":8,"questPhase":2,"flag":2,"leaderSvtId":42,"svtEquipIds":[29]}],
            "npcSvtFollower":[{"id":42,"flag":4,"svtId":101}]});
        let mut deck = json!({"svts":[{"id":2,"initPos":2,"userSvtId":0,"isFollowerSvt":true,
            "npcFollowerSvtId":42,"svtId":101,"svtEquipIds":[0],"userSvtEquipIds":[],"equipTarget2SkillChange":0,"followerType":4}]});
        let script = json!({"useEventDeckNo":1});
        let check = |deck: &Value| submitted(&master, (8, 2), &script, deck);
        assert!(!check(&deck)?.context("submitted NPC")?.mixed);
        assert!(submitted(&master, (8, 1), &script, &deck).is_err());
        assert!(submitted(&master, (8, 2), &json!({}), &deck).is_err());
        let mut second = deck["svts"][0].clone();
        second["id"] = json!(3);
        second["initPos"] = json!(3);
        second["npcFollowerSvtId"] = json!(0);
        second["svtId"] = json!(0);
        second["followerType"] = json!(-1);
        rows_mut(&mut deck, "svts")?.push(second);
        assert!(check(&deck)?.context("additional support")?.mixed);
        for (key, bad) in [
            ("userSvtId", json!(12)),
            ("svtEquipIds", json!([31])),
            ("followerType", json!(3)),
            ("npcFollowerSvtId", json!(43)),
        ] {
            let mut invalid = deck.clone();
            invalid["svts"][0][key] = bad;
            assert!(check(&invalid).is_err());
        }
        Ok(())
    }
    #[test]
    fn decoder_refuses_duplicate_keys_trailing_data_and_oversized_declarations() {
        for bytes in [
            vec![0x82, 0xa1, b'x', 0, 0xa1, b'x', 1],
            vec![0xc0, 0xc0],
            vec![0xdb, 255, 255, 255, 255],
            vec![0xdd, 255, 255, 255, 255],
            vec![0xc4, 0],
        ] {
            assert!(unpack(&STANDARD.encode(bytes)).is_err());
        }
    }
    #[test]
    fn decoder_requires_native_types_and_ordinary_grand_shape() -> Result<()> {
        let mut f = fields();
        decode(&f)?;
        f.insert("grandSvtInfo".into(), json!(packed(&json!([]))));
        decode(&f)?;
        f.insert("phase".into(), json!("1"));
        assert!(decode(&f).is_err());
        f = fields();
        f.insert("grandSvtInfo".into(), json!(packed(&json!({}))));
        assert!(decode(&f).is_err());
        f = fields();
        f.insert("extra".into(), json!(1));
        assert!(decode(&f).is_err());
        Ok(())
    }
    #[test]
    fn save_changes_only_event_deck_and_keeps_rejected_proposal_unchanged() -> Result<()> {
        let master = json!({"mstQuest":[{"id":2000101,"type":1,"spotId":10}],"mstQuestGroup":[{"questId":2000101,"type":1,"groupId":80044}],"mstEvent":[{"id":80044,"type":12}],"mstSpot":[{"id":10,"warId":201}],"mstSvt":[{"id":101,"type":1,"cost":1}]});
        let mut tables = json!({"userGame":[{"userId":7,"activeDeckId":1,"costMax":20,"qp":100}],"userDeck":[{"id":1,"userId":7,"deckNo":1,"name":"synthetic","cost":0,"deckInfo":{}}],"userSvt":[{"id":11,"userId":7,"svtId":101,"status":0,"dispLimitCount":0}],"userEquip":[{"id":1}],"userEventDeck":[],"battle":[]});
        let binding =
            json!({"quest_id":2000101,"phase":1,"initial_deck_no":0,"requested_deck_no":1});
        let stage = json!({"completed":true,"signed_up":true});
        let before = tables.clone();
        let request = decode(&fields())?;
        save(&master, &mut tables, &request, &binding, &stage)?;
        assert_eq!(
            tables["userEventDeck"],
            json!([{"userId":7,"eventId":80044,"deckNo":1,"deckInfo":request.deck}])
        );
        tables["userEventDeck"] = json!([]);
        assert_eq!(tables, before);
        let incomplete = json!({"completed":false,"signed_up":true});
        assert!(save(&master, &mut tables, &request, &binding, &incomplete).is_err());
        assert_eq!(tables, before);
        tables["userSvt"][0]["status"] = json!(2);
        let invalid = tables.clone();
        assert!(save(&master, &mut tables, &request, &binding, &stage).is_err());
        assert_eq!(tables, invalid);
        Ok(())
    }
}
