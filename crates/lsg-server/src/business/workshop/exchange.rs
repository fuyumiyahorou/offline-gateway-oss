//! The wire shop and the purchase master may use different rerun aliases.
//! Admit by purchase owner, but preserve the client's display grouping.
use super::*;

pub(crate) fn open_events(history: &Value, counts: &BTreeMap<String, i64>) -> BTreeSet<i64> {
    history
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|f| list(f, "events"))
        .filter_map(Value::as_i64)
        .filter(|&e| e > 0 && historical::exchange_open(counts, e))
        .collect()
}

fn valid(row: &Value) -> bool {
    row["shopType"] == 1
        && row["payType"] == 6
        && n(row, "eventId") > 0
        && n(row, "id") > 0
        && interlude_opening(row).is_none()
        && selection_gate(row).is_none()
}
pub(super) fn listed(history: &Value, row: &Value) -> bool {
    valid(row)
        && history.as_array().into_iter().flatten().any(|f| {
            list(f, "events").any(|v| v == &row["eventId"])
                && list(f, "shopIds").any(|v| v == &row["id"])
        })
}
fn extend(row: &mut Value, field: &str) {
    if n(row, field) < i64::from(i32::MAX) {
        row[field] = json!(i32::MAX);
    }
}
pub(super) fn extend_offer(row: &mut Value, at: i64) -> bool {
    if n(row, "openedAt") > at || at >= i64::from(i32::MAX) {
        return false;
    }
    extend(row, "closedAt");
    true
}
pub(super) fn item_live(item: &Value, at: i64, event: Option<i64>) -> bool {
    n(item, "startedAt") <= at
        && (at < n(item, "endedAt")
            || event.is_some_and(|e| item["eventId"] == 0 || item["eventId"] == e)
                && at < i64::from(i32::MAX))
}

#[derive(Default)]
pub(crate) struct ExchangeWindow {
    events: BTreeSet<i64>,
    items: BTreeSet<(i64, i64)>,
}
impl ExchangeWindow {
    pub(crate) const GUIDE_EVENT: i64 = 80627;
    pub(crate) const ORIGINAL: i64 = 109837340;
    pub(crate) const ALTERNATE: i64 = 705400;

    // Both reward tabs have the same alternate speaker in the event voice table.
    // Leave custom lineups, costumes and the original guide's release rules intact.
    pub(crate) fn restore_guide(view: &mut Value, visible: &BTreeSet<i64>) -> Result<bool> {
        if !visible.contains(&Self::GUIDE_EVENT) {
            return Ok(false);
        }
        let mut changed = false;
        for row in view.as_array_mut().context("exchange scenes")? {
            if row["eventId"] == Self::GUIDE_EVENT
                && matches!(
                    (row["slot"].as_i64(), row["type"].as_i64()),
                    (Some(0), Some(3)) | (Some(1), Some(1))
                )
                && row["guideImageIds"] == json!([Self::ORIGINAL])
                && row["guideLimitCounts"] == json!([0])
            {
                row["guideImageIds"][0] = json!(Self::ALTERNATE);
                changed = true;
            }
        }
        Ok(changed)
    }

    pub(crate) fn project(
        shops: &mut Value,
        source: &Value,
        history: &Value,
        open: &BTreeSet<i64>,
        at: i64,
    ) -> Result<Self> {
        let mut result = Self::default();
        let allowed: BTreeSet<_> = history
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|f| {
                list(f, "events")
                    .filter_map(Value::as_i64)
                    .filter(|e| open.contains(e))
                    .flat_map(move |e| {
                        list(f, "shopIds")
                            .filter_map(Value::as_i64)
                            .map(move |id| (id, e))
                    })
            })
            .collect();
        let offers: BTreeMap<_, _> = list(source, "mstShop")
            .filter(|r| {
                valid(r)
                    && n(r, "openedAt") <= at
                    && allowed.contains(&(n(r, "id"), n(r, "eventId")))
            })
            .map(|r| (n(r, "id"), r))
            .collect();
        for row in rows_mut(shops, "mstShop")? {
            let Some(offer) = offers.get(&n(row, "id")) else {
                continue;
            };
            if !valid(row) || !extend_offer(row, at) {
                continue;
            }
            let event = n(offer, "eventId");
            // Reparenting a rerun offer breaks the terminal's event-item groups.
            // Both deadlines follow this offer; only its purchase owner grants access.
            result.events.insert(n(row, "eventId"));
            result.events.insert(event);
            let mut add = |id: i64| {
                if id > 0 {
                    result.items.insert((id, event));
                }
            };
            for id in list(offer, "itemIds").filter_map(Value::as_i64) {
                add(id);
            }
            for target in list(offer, "targetIds").filter_map(Value::as_i64) {
                match n(offer, "purchaseType") {
                    1 | 18 => add(target),
                    5 => {
                        for part in list(source, "mstSetItem")
                            .filter(|p| p["id"] == target && matches!(n(p, "purchaseType"), 1 | 18))
                        {
                            add(n(part, "targetId"));
                        }
                    }
                    _ => {}
                }
            }
        }
        Ok(result)
    }
    pub(crate) fn items(&self, view: &mut Value, at: i64) -> Result<()> {
        for item in view.as_array_mut().context("exchange items")? {
            let id = n(item, "id");
            if self.items.range((id, 0)..=(id, i64::MAX)).any(|&(_, e)| {
                item_live(item, at, Some(e)) && (item["eventId"] == 0 || item["eventId"] == e)
            }) {
                extend(item, "endedAt");
            }
        }
        Ok(())
    }
    pub(crate) fn events(&self, view: &mut Value, at: i64) -> Result<BTreeSet<i64>> {
        master_view::archive_terminal(view)?;
        let mut visible = BTreeSet::new();
        for row in view.as_array_mut().context("exchange events")? {
            if !self.events.contains(&n(row, "id")) || n(row, "startedAt") > at {
                continue;
            }
            // A shop extension must never restart an event or advertise a blank notice.
            if row["bannerId"] == 0 && row["noticeBannerId"] == 0 && n(row, "endedAt") <= at {
                extend(row, "noticeAt");
            }
            extend(row, "finishedAt");
            if at < n(row, "finishedAt") {
                visible.insert(n(row, "id"));
            }
        }
        Ok(visible)
    }

    // The enhancement menu dereferences a detail even for exchange-only events.
    // Early archives predate that table. Never overwrite a real event's rules.
    pub(crate) fn complete_details(view: &mut Value, visible: &BTreeSet<i64>) -> Result<()> {
        let rows = view.as_array_mut().context("exchange details")?;
        let present: BTreeSet<_> = rows.iter().map(|row| n(row, "eventId")).collect();
        for id in visible.difference(&present) {
            rows.push(json!({
                "eventId": id, "script": {}, "flag": 0, "eventGaugeType": 0,
                "condQuestId": 0, "condQuestPhase": 0, "condMessage": "",
                "shopCondQuestId": 0, "shopCondQuestPhase": 0, "shopCondMessage": "",
                "entryCondMessage": "", "pointImageId": 0, "rewardButtonImageId": 0,
                "tutorialImageIds": []
            }));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exchange_only_details_are_neutral_scoped_and_idempotent() -> Result<()> {
        let window = ExchangeWindow {
            events: BTreeSet::from([1, 2, 3, 5]),
            ..Default::default()
        };
        let mut events = json!([{"id":1,"endedAt":OLD},{"id":2,"endedAt":OLD},
            {"id":3,"startedAt":AT+1},{"id":4,"endedAt":OLD}]);
        let visible = window.events(&mut events, AT)?;
        assert_eq!(visible, BTreeSet::from([1, 2]));
        let mut details = json!([{"eventId":2,"script":{"rule":true},"shopCondQuestId":9}]);
        let original = details[0].clone();
        for _ in 0..2 {
            ExchangeWindow::complete_details(&mut details, &visible)?;
        }
        assert_eq!(details.as_array().unwrap().len(), 2);
        assert_eq!(details[0], original);
        assert_eq!(details[1]["eventId"], 1);
        assert_eq!(details[1]["script"], json!({}));
        assert_eq!(details[1]["flag"], 0);
        assert_eq!(events[0]["endedAt"], OLD);
        Ok(())
    }
    const AT: i64 = 1_797_242_000;
    const OLD: i64 = 1_451_520_000;
    fn fixture() -> Value {
        json!({"_history":[{"events":[80],"shopIds":[7],"tokens":[901],"quests":[{"id":5}]}],
          "mstEvent":[{"id":80,"type":12,"bannerId":0,"noticeBannerId":0,"noticeAt":1,"endedAt":OLD,"finishedAt":OLD},
                      {"id":81,"type":22,"bannerId":0,"noticeBannerId":0,"endedAt":OLD,"finishedAt":1893423600}],
          "mstShop":[{"id":7,"baseShopId":7,"eventId":80,"shopType":1,"openedAt":1435708800,"closedAt":OLD,"prices":[50],"itemIds":[901],"payType":6,"purchaseType":1,"limitNum":1,"setNum":1,"targetIds":[6517]}],
          "mstItem":[{"id":901,"eventId":80,"startedAt":1435708800,"endedAt":OLD},
              {"id":6517,"type":2,"startedAt":1435708800,"endedAt":1767139200,"eventId":0,"maxNum":0,"isPresent":false},
              {"id":902,"eventId":80,"startedAt":1,"endedAt":OLD}]})
    }
    fn project(master: &Value, counts: &BTreeMap<String, i64>) -> Result<Value> {
        let history = &master["_history"];
        let mut view = project_master(master, AT)?;
        let window = ExchangeWindow::project(
            &mut view,
            master,
            history,
            &open_events(history, counts),
            AT,
        )?;
        window.events(&mut view["mstEvent"], AT)?;
        window.items(&mut view["mstItem"], AT)?;
        Ok(view)
    }
    #[test]
    fn rerun_keeps_wire_group_and_checks_purchase_owner() -> Result<()> {
        let m = fixture();
        let mut view = m.clone();
        view["mstShop"][0]["eventId"] = json!(81);
        let mut counts = BTreeMap::from([("history:shop:81".to_owned(), 1)]);
        let history = &m["_history"];
        let project = |view: &mut Value, counts: &BTreeMap<String, i64>| {
            ExchangeWindow::project(view, &m, history, &open_events(history, counts), AT)
        };
        project(&mut view, &counts)?;
        assert_eq!(view["mstShop"][0]["closedAt"], OLD);
        assert!(offer(&m, 7, AT, &counts).is_err());
        counts.clear();
        historical::activate(&history[0], &mut counts)?;
        let window = project(&mut view, &counts)?;
        window.events(&mut view["mstEvent"], AT)?;
        let wire = &view["mstShop"][0];
        assert_eq!(wire["eventId"], 81);
        assert!(n(wire, "closedAt") > AT);
        assert!(n(&view["mstEvent"][1], "finishedAt") > AT);
        assert_eq!(offer(&m, 7, AT, &counts)?["eventId"], 80);
        Ok(())
    }

    #[test]
    fn archived_windows_are_scoped_to_admitted_offers() -> Result<()> {
        let mut m = fixture();
        let mut c = BTreeMap::new();
        let closed = project(&m, &c)?;
        assert_eq!(closed["mstEvent"][1]["finishedAt"], OLD);
        assert_eq!(closed["mstShop"][0]["closedAt"], OLD);
        historical::activate(&m["_history"][0], &mut c)?;
        let open = project(&m, &c)?;
        let event = &open["mstEvent"][0];
        assert!(n(event, "finishedAt") > AT && n(event, "noticeAt") > AT);
        assert_eq!(event["endedAt"], OLD);
        assert_eq!(open["mstEvent"][1]["finishedAt"], OLD);
        assert!(n(&open["mstShop"][0], "closedAt") > AT);
        for i in 0..2 {
            assert!(n(&open["mstItem"][i], "endedAt") > AT);
        }
        assert_eq!(open["mstItem"][2]["endedAt"], OLD);
        assert_eq!(project(&open, &c)?, open);
        m["mstEvent"][0]["noticeBannerId"] = json!(3);
        assert_eq!(project(&m, &c)?["mstEvent"][0]["noticeAt"], 1);
        m["mstShop"][0]["openedAt"] = json!(AT + 1);
        assert_eq!(project(&m, &c)?["mstShop"][0]["closedAt"], OLD);
        assert!(offer(&m, 7, AT, &c).is_err());
        m["mstShop"][0]["openedAt"] = json!(1);
        m["_history"][0]["shopIds"] = json!([]);
        assert_eq!(project(&m, &c)?["mstEvent"][0]["finishedAt"], OLD);
        assert!(offer(&m, 7, AT, &c).is_err());
        Ok(())
    }
    #[test]
    fn expired_pack_purchase_after_completion_keeps_stock_and_pool_closed() -> Result<()> {
        let m = fixture();
        let mut c = BTreeMap::new();
        let mut t = json!({"userGame":[{"userId":9}],"userItem":[{"userId":9,"itemId":901,"num":150}],"userShop":[],"battle":[],"userQuest":[{"questId":5,"clearNum":1}]});
        let fields = serde_json::from_value(json!({"id":7,"num":1}))?;
        assert!(purchase(&m, &mut t, &mut c, &fields, AT).is_err());
        historical::activate(&m["_history"][0], &mut c)?;
        historical::reconcile(&m["_history"], &t, &mut c);
        assert_eq!(c.get("history:shop:80"), Some(&1));
        assert!(n(&project(&m, &c)?["mstEvent"][0], "finishedAt") > AT);
        assert!(credit(&m, &mut t, 6517, 1, AT).is_err());
        assert_eq!(purchase(&m, &mut t, &mut c, &fields, AT)?, json!({}));
        assert_eq!(t["userItem"][0]["num"], 100);
        assert_eq!(t["userItem"][1]["itemId"], 6517);
        assert_eq!(t["userItem"][1]["num"], 1);
        assert_eq!(t["userShop"][0]["num"], 1);
        assert!(purchase(&m, &mut t, &mut c, &fields, AT).is_err());
        assert_eq!(t["userItem"][0]["num"], 100);
        Ok(())
    }

    #[tokio::test]
    async fn expired_pack_shop_purchase_http_commits_once() -> Result<()> {
        use tower::ServiceExt;
        let dir = tempfile::tempdir()?;
        let config = crate::business::tests::fixture(dir.path())?;
        let mut gateway = Gateway::load(&config)?;
        let master = fixture();
        let slot = &mut gateway.slots[0];
        historical::activate(&master["_history"][0], &mut slot.counters)?;
        slot.tables["userShop"] = json!([]);
        slot.tables["userItem"] =
            json!([{"userId":1,"itemId":901,"num":150,"createdAt":OLD,"updatedAt":OLD}]);
        let mut fields = BTreeMap::from([
            ("userId".into(), slot.identity.user_id.to_string()),
            ("authKey".into(), slot.identity.auth_key.clone()),
            ("id".into(), "7".into()),
            ("num".into(), "1".into()),
            ("idempotencyKey".into(), "archive-exchange".into()),
        ]);
        fields.insert(
            "authCode".into(),
            auth::auth_code(&fields, &slot.identity.secret_key)?,
        );
        let rev = revision(&slot.hot)?;
        gateway.workshop_master = Some(master);
        let shared = Arc::new(Mutex::new(gateway));
        let app = shared_router(shared.clone())?;
        for _ in 0..2 {
            let req = axum::http::Request::builder()
                .method("POST")
                .uri("/shop/purchase")
                .header("content-type", "application/x-www-form-urlencoded")
                .body(axum::body::Body::from(auth::encode_form(&fields)))?;
            let response = app.clone().oneshot(req).await?;
            assert_eq!(response.status(), 200);
            let _body = axum::body::to_bytes(response.into_body(), usize::MAX).await?;
        }
        let guard = shared.lock().unwrap();
        let hot = &guard.slots[0].hot;
        assert_eq!(revision(hot)?, rev + 1);
        let saved = lsg_store::state(hot)?;
        assert_eq!(saved["userShop"][0]["num"], 1);
        assert_eq!(saved["userItem"][0]["num"], 100);
        assert_eq!(saved["userItem"][1]["itemId"], 6517);
        assert_eq!(saved["userItem"][1]["num"], 1);
        Ok(())
    }
}

#[test]
fn exchange_guide_only_changes_the_two_original_tabs() -> Result<()> {
    let mut data = json!([
        {"eventId":80627,"slot":0,"type":3,"guideImageIds":[109837340],"guideLimitCounts":[0],"flag":2},
        {"eventId":80627,"slot":1,"type":1,"guideImageIds":[109837340],"guideLimitCounts":[0]},
        {"eventId":80627,"slot":1,"type":1,"guideImageIds":[109837340],"guideLimitCounts":[1]},
        {"eventId":80627,"slot":0,"type":3,"guideImageIds":[109837340,9],"guideLimitCounts":[0,0]},
        {"eventId":80627,"slot":2,"type":1,"guideImageIds":[109837340],"guideLimitCounts":[0]},
        {"eventId":80628,"slot":1,"type":1,"guideImageIds":[109837340],"guideLimitCounts":[0]}
    ]);
    let mut expected = data.clone();
    assert!(!ExchangeWindow::restore_guide(&mut data, &BTreeSet::new())?);
    assert_eq!(data, expected);
    let active = BTreeSet::from([80627]);
    assert!(ExchangeWindow::restore_guide(&mut data, &active)?);
    assert!(!ExchangeWindow::restore_guide(&mut data, &active)?);
    for i in [0, 1] {
        expected[i]["guideImageIds"][0] = json!(705400);
    }
    assert_eq!(data, expected);
    Ok(())
}
