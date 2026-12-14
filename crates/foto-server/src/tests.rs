use super::*;
use axum::http::Request as HttpRequest;
use tower::ServiceExt;

fn app() -> (tempfile::TempDir, Shared, Router) {
    let dir = tempfile::tempdir().unwrap();
    let cfg = Config {
        library: dir.path().join("lib"),
        port: 0,
        token: "secret".into(),
    };
    let st = AppState::new(cfg, None).unwrap();
    let r = router(st.clone());
    (dir, st, r)
}

fn from(ip: [u8; 4]) -> ConnectInfo<SocketAddr> {
    ConnectInfo(SocketAddr::from((ip, 5555)))
}

async fn call(
    r: &Router,
    ip: [u8; 4],
    method: &str,
    uri: &str,
    headers: &[(&str, &str)],
    body: Vec<u8>,
) -> (StatusCode, serde_json::Value) {
    let mut req = HttpRequest::builder().method(method).uri(uri);
    for (k, v) in headers {
        req = req.header(*k, *v);
    }
    let mut req = req.body(Body::from(body)).unwrap();
    req.extensions_mut().insert(from(ip));
    let res = r.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = axum::body::to_bytes(res.into_body(), usize::MAX)
        .await
        .unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null),
    )
}

const PHONE: [u8; 4] = [192, 168, 1, 50];
const HERE: [u8; 4] = [127, 0, 0, 1];

#[tokio::test]
async fn the_library_api_is_closed_to_other_machines() {
    let (_d, _st, r) = app();
    assert_eq!(
        call(&r, PHONE, "GET", "/api/state", &[], vec![]).await.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        call(&r, HERE, "GET", "/api/state", &[], vec![]).await.0,
        StatusCode::OK
    );
}

#[tokio::test]
async fn phones_need_the_pairing_token() {
    let (_d, _st, r) = app();
    let body = br#"{"device":"Pixel"}"#.to_vec();
    let json = [("content-type", "application/json")];
    assert_eq!(
        call(&r, PHONE, "POST", "/m/hello", &json, body.clone())
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    let ok = [
        ("content-type", "application/json"),
        ("x-foto-token", "secret"),
    ];
    assert_eq!(
        call(&r, PHONE, "POST", "/m/hello", &ok, body).await.0,
        StatusCode::OK
    );
}

#[tokio::test]
async fn a_phone_upload_goes_through_check_chunks_resume_and_finish() {
    let (_d, st, r) = app();
    let mut events = st.events.subscribe();
    let h = [
        ("content-type", "application/json"),
        ("x-foto-token", "secret"),
    ];
    let bytes: Vec<u8> = (0..300_000u32).map(|i| (i % 253) as u8).collect();
    let quick = foto_core::hash::quick_of_bytes(&bytes);
    let check =
        serde_json::to_vec(&json!({"files": [{"size": bytes.len(), "quick": quick}]})).unwrap();
    let (_, v) = call(&r, PHONE, "POST", "/m/check", &h, check.clone()).await;
    assert_eq!(v["known"][0], false);

    let begin = serde_json::to_vec(
        &json!({"key": "VID_1.mp4|300000|1", "name": "VID_1.mp4", "size": bytes.len(),
        "last_modified": 1_700_000_000_000i64, "quick": quick, "device": "Pixel 8"}),
    )
    .unwrap();
    let (s, up) = call(&r, PHONE, "POST", "/m/uploads", &h, begin.clone()).await;
    assert_eq!(s, StatusCode::OK);
    let id = up["id"].as_str().unwrap().to_string();

    let put = |off: usize, end: usize, hash: Option<String>| {
        let chunk = bytes[off..end].to_vec();
        let hash = hash.unwrap_or_else(|| foto_core::hash::hash_bytes(&chunk));
        let r = r.clone();
        let id = id.clone();
        async move {
            call(
                &r,
                PHONE,
                "PUT",
                &format!("/m/uploads/{id}?offset={off}"),
                &[("x-foto-token", "secret"), ("x-chunk-hash", &hash)],
                chunk,
            )
            .await
        }
    };
    assert_eq!(put(0, 100_000, None).await.1["received"], 100_000);
    // Damaged chunk: refused, nothing counted.
    assert_eq!(
        put(100_000, 200_000, Some("bad".into())).await.0,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    // A chunk from the wrong place: told where to go on.
    let (s, v) = put(150_000, 200_000, None).await;
    assert_eq!(
        (s, v["received"].as_u64()),
        (StatusCode::CONFLICT, Some(100_000))
    );
    // The phone reconnects and asks again for the same file.
    let (_, again) = call(&r, PHONE, "POST", "/m/uploads", &h, begin).await;
    assert_eq!(
        (again["id"].as_str(), again["received"].as_u64()),
        (Some(id.as_str()), Some(100_000))
    );
    put(100_000, 300_000, None).await;
    let fin = serde_json::to_vec(&json!({"hash": foto_core::hash::hash_bytes(&bytes)})).unwrap();
    let (s, v) = call(
        &r,
        PHONE,
        "POST",
        &format!("/m/uploads/{id}/finish"),
        &h,
        fin,
    )
    .await;
    assert_eq!(
        (s, v["status"].as_str()),
        (StatusCode::OK, Some("imported"))
    );
    assert_eq!(v["item"]["source"], "Pixel 8");

    let (_, v) = call(&r, PHONE, "POST", "/m/check", &h, check).await;
    assert_eq!(v["known"][0], true);
    let mut saw_import = false;
    while let Ok(e) = events.try_recv() {
        saw_import |= matches!(e, Event::Imported { .. });
    }
    assert!(saw_import);
    let (_, list) = call(&r, HERE, "GET", "/api/media", &[], vec![]).await;
    assert_eq!(list.as_array().unwrap().len(), 1);
}
