//! Query changes through the JMAP request boundary.

use anyhow::{Context, Result};
use serde_json::json;

use super::Fixture;

#[tokio::test]
async fn added_email_is_returned_at_its_sorted_position() -> Result<()> {
    let fixture = Fixture::new().await?;
    fixture.deliver(1, "First", 100).await?;
    let account = fixture.account();
    let query = fixture.request(json!([["Email/query", {"accountId": account, "sort": [{"property": "receivedAt", "isAscending": false}]}, "q"]])).await?;
    let state = query[0][1]["queryState"]
        .as_str()
        .context("query state")?
        .to_owned();
    fixture.deliver(2, "Second", 200).await?;
    let calls = fixture.request(json!([
        ["Email/queryChanges", {"accountId": account, "sinceQueryState": state, "sort": [{"property": "receivedAt", "isAscending": false}], "calculateTotal": true}, "c"],
        ["Email/query", {"accountId": account, "sort": [{"property": "receivedAt", "isAscending": false}]}, "q"]
    ])).await?;
    assert_eq!(calls[0][0], "Email/queryChanges");
    assert_eq!(calls[0][1]["removed"], json!([]));
    assert_eq!(
        calls[0][1]["added"],
        json!([{"id": calls[1][1]["ids"][0], "index": 0}])
    );
    assert_eq!(calls[0][1]["total"], 2);
    assert_eq!(calls[0][1]["newQueryState"], calls[1][1]["queryState"]);
    let too_many = fixture.request(json!([["Email/queryChanges", {"accountId": account, "sinceQueryState": state, "maxChanges": 0}, "c"]])).await?;
    assert_eq!(too_many[0][1]["type"], "tooManyChanges");
    Ok(())
}

#[tokio::test]
async fn mailbox_count_changes_are_reinserted() -> Result<()> {
    let fixture = Fixture::new().await?;
    let account = fixture.account();
    let query = fixture
        .request(json!([["Mailbox/query", {"accountId": account}, "q"]]))
        .await?;
    let state = query[0][1]["queryState"]
        .as_str()
        .context("query state")?
        .to_owned();
    fixture.deliver(1, "First", 100).await?;
    let result = fixture.request(json!([["Mailbox/queryChanges", {"accountId": account, "sinceQueryState": state}, "c"]])).await?;
    assert_eq!(result[0][0], "Mailbox/queryChanges");
    assert_ne!(
        result[0][1]["removed"].as_array().context("removed")?.len(),
        0
    );
    assert_ne!(result[0][1]["added"].as_array().context("added")?.len(), 0);
    Ok(())
}

#[tokio::test]
async fn unsupported_thread_queries_advertise_and_return_no_changes() -> Result<()> {
    let fixture = Fixture::new().await?;
    fixture.deliver(1, "First", 100).await?;
    let account = fixture.account();
    let calls = fixture.request(json!([
        ["Email/query", {"accountId": account, "filter": {"someInThreadHaveKeyword": "$seen"}}, "q"],
        ["Email/queryChanges", {"accountId": account, "sinceQueryState": "0", "filter": {"someInThreadHaveKeyword": "$seen"}}, "c"],
        ["Email/query", {"accountId": account, "collapseThreads": true}, "t"],
        ["Email/queryChanges", {"accountId": account, "sinceQueryState": "0", "collapseThreads": true}, "d"]
    ])).await?;
    assert_eq!(calls[0][1]["canCalculateChanges"], false);
    assert_eq!(calls[1][1]["type"], "cannotCalculateChanges");
    assert_eq!(calls[2][1]["canCalculateChanges"], false);
    assert_eq!(calls[3][1]["type"], "cannotCalculateChanges");
    Ok(())
}

#[tokio::test]
async fn immutable_query_ignores_keyword_updates_but_mutable_query_reports_them() -> Result<()> {
    let fixture = Fixture::new().await?;
    fixture.deliver(1, "First", 100).await?;
    let account = fixture.account();
    let query = fixture
        .request(json!([["Email/query", {"accountId": account}, "q"]]))
        .await?;
    let state = query[0][1]["queryState"].as_str().context("state")?;
    let id = query[0][1]["ids"][0].as_str().context("email id")?;
    let updated = fixture.request(json!([["Email/set", {"accountId": account, "update": {id: {"keywords/$seen": true}}}, "s"]])).await?;
    assert!(updated[0][1]["updated"].get(id).is_some(), "{updated:?}");
    let changes = fixture.request(json!([
        ["Email/queryChanges", {"accountId": account, "sinceQueryState": state, "filter": {"subject": "First"}}, "i"],
        ["Email/queryChanges", {"accountId": account, "sinceQueryState": state, "filter": {"hasKeyword": "$seen"}}, "m"]
    ])).await?;
    assert_eq!(changes[0][1]["removed"], json!([]));
    assert_eq!(changes[0][1]["added"], json!([]));
    assert_eq!(changes[1][1]["removed"], json!([id]));
    assert_eq!(changes[1][1]["added"], json!([{"id": id, "index": 0}]));
    Ok(())
}

#[tokio::test]
async fn up_to_id_limits_immutable_additions_and_invalid_states_are_rejected() -> Result<()> {
    let fixture = Fixture::new().await?;
    fixture.deliver(1, "First", 100).await?;
    let account = fixture.account();
    let sort = json!([{"property": "receivedAt", "isAscending": true}]);
    let query = fixture
        .request(json!([
            ["Email/query", {"accountId": account, "sort": sort}, "q"],
            ["Mailbox/get", {"accountId": account}, "m"]
        ]))
        .await?;
    let state = query[0][1]["queryState"].as_str().context("state")?;
    let id = query[0][1]["ids"][0].as_str().context("email id")?;
    let mailbox = query[1][1]["list"][0]["id"]
        .as_str()
        .context("mailbox id")?;
    fixture.deliver(2, "Earlier", 50).await?;
    fixture.deliver(3, "Later", 150).await?;
    let changes = fixture.request(json!([
        ["Email/queryChanges", {"accountId": account, "sinceQueryState": state, "sort": sort, "upToId": id}, "c"],
        ["Email/query", {"accountId": account, "sort": sort}, "q"],
        ["Email/queryChanges", {"accountId": account, "sinceQueryState": "18446744073709551615"}, "bad"],
        ["Email/queryChanges", {"accountId": account, "sinceQueryState": state, "sort": sort, "upToId": "missing"}, "absent"],
        ["Email/queryChanges", {"accountId": account, "sinceQueryState": state, "sort": sort, "upToId": id, "filter": {"inMailbox": mailbox}}, "mutable"]
    ])).await?;
    assert_eq!(
        changes[0][1]["added"],
        json!([{"id": changes[1][1]["ids"][0], "index": 0}])
    );
    assert_eq!(changes[2][1]["type"], "cannotCalculateChanges");
    let all_additions = json!([
        {"id": changes[1][1]["ids"][0], "index": 0},
        {"id": changes[1][1]["ids"][2], "index": 2}
    ]);
    assert_eq!(changes[3][1]["added"], all_additions);
    assert_eq!(changes[4][1]["added"], all_additions);
    Ok(())
}
