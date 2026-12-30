use super::*;
use axum::{
    body::{Body, to_bytes},
    http::Request,
};
use serde_json::Value;

async fn call(f: &Fixture, method: &str, path: &str, input: Value, status: u16) -> Value {
    let response = api::router(f.app.clone(), f._temp.path().into())
        .oneshot(
            Request::builder()
                .method(method)
                .uri(format!("/api/v1/{path}"))
                .header("host", "127.0.0.1")
                .header("authorization", "Bearer test-token")
                .header("content-type", "application/json")
                .header("idempotency-key", id())
                .body(Body::from(input.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    let code = response.status().as_u16();
    let bytes = to_bytes(response.into_body(), 4 * 1024 * 1024)
        .await
        .unwrap();
    assert_eq!(code, status, "{path}: {}", String::from_utf8_lossy(&bytes));
    serde_json::from_slice(&bytes).unwrap()
}
#[tokio::test]
async fn nfo_mapping_cancelled_preview_never_authorizes_writes() {
    let f = Fixture::empty().await;
    let root = Path::new(&f.output);
    fs::write(root.join("ABC-123.mp4"), b"sample").unwrap();
    let nfo = root.join("movie.nfo");
    let bytes = "<movie><tag>APPLE</tag></movie>";
    fs::write(&nfo, bytes).unwrap();
    let mut s = call(&f, "GET", "settings", Value::Null, 200).await;
    s["settings"]["nfo_mappings"] = rules();
    call(&f, "PUT", "settings", s, 200).await;
    let idx = ottertrove_engine::library_index::queue(&f.app, &f.library.id, &id())
        .await
        .unwrap();
    let job: Job = sqlx::query_as("SELECT * FROM jobs WHERE id=?")
        .bind(idx)
        .fetch_one(&f.app.db)
        .await
        .unwrap();
    ottertrove_engine::library_index::execute(
        &f.app,
        &job,
        &f.library.id,
        &db::settings(&f.app.db).await.unwrap().1,
    )
    .await
    .unwrap();
    let preview = call(
        &f,
        "POST",
        "nfo-mappings/previews",
        json!({"library_ids":[f.library.id]}),
        202,
    )
    .await;
    let pid = preview["job_id"].as_str().unwrap();
    call(&f, "POST", &format!("jobs/{pid}/cancel"), Value::Null, 200).await;
    call(
        &f,
        "POST",
        &format!("nfo-mappings/previews/{pid}/apply"),
        Value::Null,
        409,
    )
    .await;
    assert_eq!(fs::read_to_string(&nfo).unwrap(), bytes);
    call(&f, "POST", &format!("jobs/{pid}/retry"), Value::Null, 202).await;
    let runner = tokio::spawn(scheduler::run(f.app.clone()));
    assert_eq!(finished(&f.app, pid).await.status, "succeeded");
    let p = format!("nfo-mappings/previews/{pid}/apply");
    let apply = call(&f, "POST", &p, Value::Null, 202).await;
    let aid = apply["job_id"].as_str().unwrap();
    assert_eq!(finished(&f.app, aid).await.status, "succeeded");
    assert_eq!(fs::read_to_string(&nfo).unwrap(), "<movie></movie>");
    f.app.stop.cancel();
    runner.await.unwrap().unwrap();
}

fn rules() -> Value {
    json!([
        {"id":"1","scope":"both","source":"apple","action":"replace","target":"苹果","enabled":true},
        {"id":"2","scope":"genre","source":"苹果","action":"replace","target":"水果","enabled":true},
        {"id":"3","scope":"tag","source":"APPLE","action":"remove","target":"","enabled":true}
    ])
}
#[tokio::test]
async fn nfo_mapping_rules_affect_output_only() {
    let f = Fixture::new("copy").await;
    let mut s = call(&f, "GET", "settings", Value::Null, 200).await;
    s["settings"]["nfo_mappings"] = rules();
    s["settings"]["output"]["custom_genres"] = json!([" Apple ", "pineapple", "水果"]);
    s["settings"]["output"]["custom_tags"] = json!(["Apple"]);
    s["settings"]["nfo"] = json!(true);
    call(&f, "PUT", "settings", s, 200).await;
    let plan = organize::create(&f.app, &f.media).await.unwrap();
    let nfo = plan
        .operations
        .iter()
        .find(|op| op.kind == "nfo")
        .unwrap()
        .content
        .as_ref()
        .unwrap();
    assert_eq!(nfo.matches("<genre>水果</genre>").count(), 1);
    assert!(nfo.contains("<genre>pineapple</genre>") && !nfo.contains("<tag>Apple"));
    let mut cycle = rules();
    cycle[1]["target"] = json!("APPLE");
    call(
        &f,
        "POST",
        "nfo-mappings/test",
        json!({"rules":cycle,"source":"apple"}),
        400,
    )
    .await;
}

#[tokio::test]
async fn nfo_mapping_preview_apply_and_edit() {
    let f = Fixture::empty().await;
    let root = Path::new(&f.output);
    let main = root.join("movie.nfo");
    let copy = root.join("ABC-001-CD2.nfo");
    for disc in 1..=2 {
        fs::write(root.join(format!("ABC-001-CD{disc}.mkv")), b"sample").unwrap()
    }
    let original = r#"<movie><title>Original</title><genre lang="en">Apple</genre><genre>水果</genre><tag>APPLE</tag><!--note--><custom><![CDATA[<test>]]></custom><actor><name>A</name><thumb>photo</thumb></actor></movie>"#;
    fs::write(&main, original).unwrap();
    fs::write(&copy, original).unwrap();
    let mut s = call(&f, "GET", "settings", Value::Null, 200).await;
    s["settings"]["nfo_mappings"] = rules();
    call(&f, "PUT", "settings", s, 200).await;
    let runner = tokio::spawn(scheduler::run(f.app.clone()));
    let index = ottertrove_engine::library_index::queue(&f.app, &f.library.id, &id())
        .await
        .unwrap();
    assert_eq!(finished(&f.app, &index).await.status, "succeeded");
    let page = call(&f, "GET", "library-movies", Value::Null, 200).await;
    let movie = page["items"][0]["id"].as_str().unwrap();
    let path = format!("library-movies/{movie}/nfo");
    let data = call(&f, "GET", &path, Value::Null, 200).await;
    assert_eq!(data["files"].as_array().unwrap().len(), 2);
    let patch = json!({"directory":data["directory"],"primary":"movie.nfo","revision":data["revision"],"digests":{"movie.nfo":data["files"][0]["digest"]},"fields":{"title":"A & B","actress":["B"]},"origins":{"actress":[0]}});
    assert_eq!(
        call(&f, "PATCH", &path, patch.clone(), 200).await["updated"],
        1
    );
    call(&f, "PATCH", &path, patch, 409).await;
    let before = fs::read_to_string(&main).unwrap();
    assert!(
        before.contains("<title>A &amp; B</title>")
            && before.contains("<name>B</name><thumb>photo")
    );
    assert_eq!(fs::read_to_string(&copy).unwrap(), original);
    let data = call(&f, "GET", &path, Value::Null, 200).await;
    let sync = json!({"directory":data["directory"],"primary":"movie.nfo","revision":data["revision"],"digests":{"movie.nfo":data["files"][0]["digest"],"ABC-001-CD2.nfo":data["files"][1]["digest"]},"fields":{"genre":["apple","水果"]},"origins":{"genre":[0,1]}});
    assert_eq!(call(&f, "PATCH", &path, sync, 200).await["updated"], 2);
    let before = fs::read_to_string(&main).unwrap();
    for file in [&main, &copy] {
        assert!(
            fs::read_to_string(file)
                .unwrap()
                .contains(r#"<genre lang="en">apple</genre><genre>水果</genre>"#)
        )
    }
    let preview = call(
        &f,
        "POST",
        "nfo-mappings/previews",
        json!({"library_ids":[f.library.id]}),
        202,
    )
    .await;
    let pid = preview["job_id"].as_str().unwrap();
    let job = finished(&f.app, pid).await;
    assert_eq!(job.status, "succeeded", "{:?}", job.error);
    let url = format!("nfo-mappings/previews/{pid}");
    let result = call(&f, "GET", &url, Value::Null, 200).await;
    assert_eq!(result["summary"]["changed"], 2, "{result}");
    assert_eq!(result["total"], 6);
    assert_eq!(
        call(
            &f,
            "GET",
            &format!("{url}?rule=3&action=remove"),
            Value::Null,
            200
        )
        .await["total"],
        2
    );
    assert_eq!(fs::read_to_string(&main).unwrap(), before);
    fs::write(&copy, "<movie><tag>outside</tag></movie>").unwrap();
    let apply = call(&f, "POST", &format!("{url}/apply"), Value::Null, 202).await;
    call(&f, "POST", &format!("{url}/apply"), Value::Null, 409).await;
    let aid = apply["job_id"].as_str().unwrap();
    let job = finished(&f.app, aid).await;
    assert_eq!(job.status, "partially_completed", "{:?}", job.error);
    let after = fs::read_to_string(&main).unwrap();
    assert!(
        after.contains(
            r#"<genre lang="en">水果</genre><!--note--><custom><![CDATA[<test>]]></custom>"#
        ),
        "{after}"
    );
    assert!(fs::read_to_string(&copy).unwrap().contains("outside"));
    let detail = call(
        &f,
        "GET",
        &format!("library-movies/{movie}"),
        Value::Null,
        200,
    )
    .await;
    assert_eq!(detail["metadata"]["genre"], json!(["水果"]));
    assert_eq!(detail["metadata"]["output_tags"], json!([]));
    fs::write(&copy, original.replace(">Apple<", ">apple<")).unwrap();
    call(&f, "POST", &format!("jobs/{aid}/retry"), Value::Null, 202).await;
    assert_eq!(finished(&f.app, aid).await.status, "succeeded");
    assert_eq!(fs::read_to_string(&main).unwrap(), after);
    let next = call(
        &f,
        "POST",
        "nfo-mappings/previews",
        json!({"selection":{"type":"movies","movie_ids":[movie]}}),
        202,
    )
    .await;
    let job = finished(&f.app, next["job_id"].as_str().unwrap()).await;
    // Older failed lookups stored the movie UUID as the display title.
    sqlx::query(
        "UPDATE steps SET detail=json_set(detail,'$.title',name,'$.error','旧记录') WHERE job_id=?",
    )
    .bind(&job.id)
    .execute(&f.app.db)
    .await
    .unwrap();
    let report = call(
        &f,
        "GET",
        &format!("nfo-mappings/previews/{}?action=error", job.id),
        Value::Null,
        200,
    )
    .await;
    assert_eq!(report["items"][0]["movie_id"], movie);
    assert_eq!(report["items"][0]["title"], "A & B");
    assert_eq!(job.result.unwrap().0["changed"], 0);
    let data = call(&f, "GET", &path, Value::Null, 200).await;
    let input = json!({"directory":data["directory"],"primary":"movie.nfo","revision":data["revision"],"digests":{"movie.nfo":data["files"][0]["digest"]},"fields":{"output_tags":["Sample","Second"]},"origins":{"output_tags":[null,null]}});
    call(&f, "PATCH", &path, input, 200).await;
    let data = call(&f, "GET", &path, Value::Null, 200).await;
    let learned = json!({"source":"Sample","target":"示例","id":"learned","scope":"tag","action":"replace","enabled":true});
    let input = json!({"directory":data["directory"],"primary":"movie.nfo","revision":data["revision"],"digests":{"movie.nfo":data["files"][0]["digest"]},"fields":{"output_tags":["示例","Second"]},"origins":{"output_tags":[0,1]},"rules":[learned]});
    let response = call(&f, "PATCH", &path, input, 200).await;
    assert!(response["rules_error"].is_null());
    assert_eq!(
        call(&f, "GET", "settings", Value::Null, 200).await["settings"]["nfo_mappings"][3],
        learned
    );
    let old = fs::read_to_string(&main).unwrap();
    fs::write(&main, old.replace("示例", "Sample")).unwrap();
    let sel = json!({"selection":{"type":"filter","q":"","library_id":f.library.id,"count":1,"excluded_movie_ids":[]}});
    let preview = call(&f, "POST", "nfo-mappings/previews", sel, 202).await;
    let pid = preview["job_id"].as_str().unwrap();
    assert_eq!(finished(&f.app, pid).await.result.unwrap().0["changed"], 1);
    let mut config = call(&f, "GET", "settings", Value::Null, 200).await;
    config["settings"]["nfo_mappings"][3]["enabled"] = json!(false);
    call(&f, "PUT", "settings", config, 200).await;
    call(
        &f,
        "POST",
        &format!("nfo-mappings/previews/{pid}/apply"),
        Value::Null,
        409,
    )
    .await;
    assert!(fs::read_to_string(&main).unwrap().contains("Sample"));
    f.app.stop.cancel();
    runner.await.unwrap().unwrap();
}
