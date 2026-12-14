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

/// A phone on a "cable" that holds fixed files.
struct FakePhone {
    files: Vec<(String, Vec<u8>)>,
}

impl foto_devices::Source for FakePhone {
    fn prefix(&self) -> &'static str {
        "fake:"
    }
    fn devices(&self) -> Vec<foto_devices::Device> {
        vec![foto_devices::Device {
            id: "fake:pixel".into(),
            name: "Pixel 8".into(),
            kind: foto_devices::DeviceKind::Phone,
        }]
    }
    fn files(
        &self,
        _: &str,
        _: &mut dyn FnMut(foto_devices::Listing),
    ) -> anyhow::Result<Vec<foto_devices::RemoteFile>> {
        Ok(self
            .files
            .iter()
            .map(|(n, b)| foto_devices::RemoteFile {
                key: format!("id-{n}"),
                name: n.clone(),
                size: b.len() as u64,
                modified: None,
            })
            .collect())
    }
    fn read_each(
        &self,
        _: &str,
        files: &[foto_devices::RemoteFile],
        each: &mut foto_devices::EachFile,
    ) -> anyhow::Result<()> {
        for f in files {
            let bytes = &self.files.iter().find(|(n, _)| *n == f.name).unwrap().1;
            each(f, Ok(&mut std::io::Cursor::new(bytes.clone())));
        }
        Ok(())
    }
}

#[tokio::test]
async fn a_phone_on_a_cable_is_found_counted_and_imported_once() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = Config {
        library: dir.path().join("lib"),
        port: 0,
        token: "secret".into(),
    };
    let a: Vec<u8> = (0..5000u32).map(|i| (i % 7) as u8).collect();
    let b: Vec<u8> = (0..9000u32).map(|i| (i % 11) as u8).collect();
    let phone = FakePhone {
        files: vec![
            ("PXL_1.jpg".into(), a.clone()),
            ("VID_2.mp4".into(), b),
            ("PXL_1 copy.jpg".into(), a),
        ],
    };
    let st = AppState::with_sources(cfg, None, vec![Box::new(phone)]).unwrap();
    let s = st.clone();
    tokio::task::spawn_blocking(move || {
        devices::poll_devices(&s);
        devices::scan(&s, "fake:pixel");
        assert_eq!(s.devices.lock()["fake:pixel"].new, 3);
        devices::import(&s, "fake:pixel");
        let d = s.devices.lock()["fake:pixel"].clone();
        assert_eq!((d.state, d.total, d.new), ("ready", 3, 0));
        // Two distinct photos stored; the copy was found to be a duplicate.
        assert_eq!(
            s.library().stats().unwrap().photos + s.library().stats().unwrap().videos,
            2
        );
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn the_bluetooth_inbox_takes_finished_files_in() {
    let (dir, st, r) = app();
    let inbox = dir.path().join("Inbox");
    let body = serde_json::to_vec(&json!([{ "path": inbox, "label": "Bluetooth", "take": true }]))
        .unwrap();
    let (s, _) = call(
        &r,
        HERE,
        "PUT",
        "/api/watch-folders",
        &[("content-type", "application/json")],
        body,
    )
    .await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    // A folder inside the library is refused (it would import itself).
    let bad = serde_json::to_vec(
        &json!([{ "path": dir.path().join("lib/x"), "label": "x", "take": false }]),
    )
    .unwrap();
    assert_eq!(
        call(
            &r,
            HERE,
            "PUT",
            "/api/watch-folders",
            &[("content-type", "application/json")],
            bad
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );

    let file = inbox.join("IMG_20241214.jpg");
    std::fs::write(&file, b"pretend jpeg bytes").unwrap();
    let old = std::time::SystemTime::now() - std::time::Duration::from_secs(60);
    std::fs::File::options()
        .write(true)
        .open(&file)
        .unwrap()
        .set_modified(old)
        .unwrap();
    let s = st.clone();
    tokio::task::spawn_blocking(move || {
        devices::poll_watch_folders(&s); // first sight: might still be arriving
        assert!(file.exists());
        devices::poll_watch_folders(&s); // unchanged since: taken in
        assert!(!file.exists());
        assert_eq!(s.library().stats().unwrap().photos, 1);
    })
    .await
    .unwrap();
}

/// A phone that shows nothing until it is "unlocked".
struct LockedPhone {
    unlocked: std::sync::atomic::AtomicBool,
}

impl foto_devices::Source for LockedPhone {
    fn prefix(&self) -> &'static str {
        "locked:"
    }
    fn devices(&self) -> Vec<foto_devices::Device> {
        vec![foto_devices::Device {
            id: "locked:iphone".into(),
            name: "Apple iPhone".into(),
            kind: foto_devices::DeviceKind::Phone,
        }]
    }
    fn files(
        &self,
        _: &str,
        _: &mut dyn FnMut(foto_devices::Listing),
    ) -> anyhow::Result<Vec<foto_devices::RemoteFile>> {
        if !self.unlocked.load(std::sync::atomic::Ordering::SeqCst) {
            anyhow::bail!("no photos visible yet");
        }
        Ok(vec![foto_devices::RemoteFile {
            key: "k".into(),
            name: "IMG_1.HEIC".into(),
            size: 3,
            modified: None,
        }])
    }
    fn read_each(
        &self,
        _: &str,
        _: &[foto_devices::RemoteFile],
        _: &mut foto_devices::EachFile,
    ) -> anyhow::Result<()> {
        Ok(())
    }
}

#[tokio::test]
async fn a_phone_that_shows_nothing_is_looked_at_again() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = Config {
        library: dir.path().join("lib"),
        port: 0,
        token: "t".into(),
    };
    let phone = std::sync::Arc::new(LockedPhone {
        unlocked: false.into(),
    });
    struct ByRef(std::sync::Arc<LockedPhone>);
    impl foto_devices::Source for ByRef {
        fn prefix(&self) -> &'static str {
            self.0.prefix()
        }
        fn devices(&self) -> Vec<foto_devices::Device> {
            self.0.devices()
        }
        fn files(
            &self,
            d: &str,
            f: &mut dyn FnMut(foto_devices::Listing),
        ) -> anyhow::Result<Vec<foto_devices::RemoteFile>> {
            self.0.files(d, f)
        }
        fn read_each(
            &self,
            d: &str,
            f: &[foto_devices::RemoteFile],
            e: &mut foto_devices::EachFile,
        ) -> anyhow::Result<()> {
            self.0.read_each(d, f, e)
        }
    }
    let st = AppState::with_sources(cfg, None, vec![Box::new(ByRef(phone.clone()))]).unwrap();
    tokio::task::spawn_blocking(move || {
        devices::poll_devices(&st);
        // poll_devices lists a new device on its own thread: wait for it.
        let settle = |st: &Shared| {
            for _ in 0..200 {
                if st.devices.lock()["locked:iphone"].state != "scanning" {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        };
        settle(&st);
        assert_eq!(st.devices.lock()["locked:iphone"].state, "error");
        phone
            .unlocked
            .store(true, std::sync::atomic::Ordering::SeqCst);
        // A later poll looks again by itself.
        st.last_scan.lock().clear();
        devices::poll_devices(&st);
        settle(&st);
        let d = st.devices.lock()["locked:iphone"].clone();
        assert_eq!((d.state, d.new), ("ready", 1));
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn photos_go_onto_a_phone_once_and_never_twice() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = Config {
        library: dir.path().join("lib"),
        port: 0,
        token: "secret".into(),
    };
    // A writable "phone" (a mounted drive) that already gave the library one photo.
    let mounts = dir.path().join("mounts");
    std::fs::create_dir_all(mounts.join("PHONE/DCIM/Camera")).unwrap();
    let a: Vec<u8> = (0..5000u32).map(|i| (i % 7) as u8).collect();
    let b: Vec<u8> = (0..6000u32).map(|i| (i % 13) as u8).collect();
    std::fs::write(mounts.join("PHONE/DCIM/Camera/A.jpg"), &a).unwrap();
    let st = AppState::with_sources(
        cfg,
        None,
        vec![Box::new(foto_devices::drives::Drives::under(&mounts))],
    )
    .unwrap();
    let r = router(st.clone());
    std::fs::create_dir_all(dir.path().join("src")).unwrap();
    std::fs::write(dir.path().join("src/B.jpg"), &b).unwrap();
    st.library()
        .import_folder(&dir.path().join("src"), "Folder", |_, _| {});
    let s = st.clone();
    let id = tokio::task::spawn_blocking(move || {
        devices::poll_devices(&s);
        let id = s.devices.lock().keys().next().unwrap().clone();
        devices::scan(&s, &id);
        devices::import(&s, &id);
        id
    })
    .await
    .unwrap();

    let out = dir.path().join("For iPhone");
    let sets = json!([
        { "device": id, "name": "Phone", "mode": "device", "include": [""], "folder": null },
        { "device": "wpd:iphone", "name": "iPhone", "mode": "folder", "include": [""], "folder": out },
    ]);
    let (code, _) = call(
        &r,
        HERE,
        "PUT",
        "/api/phones",
        &[("content-type", "application/json")],
        sets.to_string().into_bytes(),
    )
    .await;
    assert_eq!(code, StatusCode::NO_CONTENT);
    let (_, v) = call(&r, HERE, "GET", "/api/phones", &[], vec![]).await;
    // The phone lacks only B; the iPhone lacks both.
    assert_eq!(v["sets"][0]["missing"], 1);
    assert_eq!(v["sets"][1]["missing"], 2);

    let s = st.clone();
    let id2 = id.clone();
    tokio::task::spawn_blocking(move || {
        phones::send(&s, &id2, false);
        phones::send(&s, "wpd:iphone", false);
    })
    .await
    .unwrap();
    let on_phone: Vec<_> = walkdir::WalkDir::new(mounts.join("PHONE/Pictures/Foto"))
        .into_iter()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_file())
        .collect();
    assert_eq!(on_phone.len(), 1);
    assert_eq!(std::fs::read(on_phone[0].path()).unwrap(), b);
    let in_folder = walkdir::WalkDir::new(&out)
        .into_iter()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_file())
        .count();
    assert_eq!(in_folder, 2);
    // Nothing left to add; the phone's own photo is untouched.
    let (_, v) = call(&r, HERE, "GET", "/api/phones", &[], vec![]).await;
    assert_eq!(
        (
            v["sets"][0]["missing"].as_u64(),
            v["sets"][1]["missing"].as_u64()
        ),
        (Some(0), Some(0))
    );
    assert!(mounts.join("PHONE/DCIM/Camera/A.jpg").exists());
    // A folder inside the library is refused.
    let bad = json!([{ "device": "x", "name": "x", "mode": "folder", "include": [], "folder": dir.path().join("lib/sub") }]);
    let (code, _) = call(
        &r,
        HERE,
        "PUT",
        "/api/phones",
        &[("content-type", "application/json")],
        bad.to_string().into_bytes(),
    )
    .await;
    assert_eq!(code, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn a_folder_import_refuses_the_library_itself() {
    let (dir, st, r) = app();
    let body = |p: &std::path::Path| json!({ "path": p }).to_string().into_bytes();
    let ct = [("content-type", "application/json")];
    let (code, _) = call(
        &r,
        HERE,
        "POST",
        "/api/import-folder",
        &ct,
        body(&st.library().root().join(".foto")),
    )
    .await;
    assert_eq!(code, StatusCode::BAD_REQUEST);
    let (code, _) = call(
        &r,
        HERE,
        "POST",
        "/api/import-folder",
        &ct,
        body(dir.path()),
    )
    .await;
    assert_eq!(code, StatusCode::BAD_REQUEST);
}
