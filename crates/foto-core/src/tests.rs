use super::*;
use crate::uploads::{ChunkError, NewUpload};
use std::path::Path;

fn lib() -> (tempfile::TempDir, Library) {
    let dir = tempfile::tempdir().unwrap();
    let lib = Library::open(dir.path().join("Library")).unwrap();
    (dir, lib)
}

/// A small real JPEG with EXIF date, make and model.
pub(crate) fn jpeg_with_exif(seed: u8, date: &str, make: &str, model: &str) -> Vec<u8> {
    let img = image::RgbImage::from_fn(16, 12, |x, y| {
        image::Rgb([seed, x as u8 * 10, y as u8 * 20])
    });
    let mut plain = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut plain, 90)
        .encode_image(&img)
        .unwrap();

    // TIFF (little endian): IFD0 { Make, Model, ExifIFD -> { DateTimeOriginal } }.
    let ascii = |s: &str| {
        let mut v = s.as_bytes().to_vec();
        v.push(0);
        v
    };
    let (make_b, model_b, date_b) = (ascii(make), ascii(model), ascii(date));
    let ifd0_off = 8u32;
    let ifd0_len = 2 + 3 * 12 + 4;
    let exif_off = ifd0_off + ifd0_len;
    let exif_len = 2 + 12 + 4;
    let data_off = exif_off + exif_len;
    let make_off = data_off;
    let model_off = make_off + make_b.len() as u32;
    let date_off = model_off + model_b.len() as u32;
    let mut t = Vec::new();
    t.extend_from_slice(b"II*\0");
    t.extend_from_slice(&ifd0_off.to_le_bytes());
    let entry = |t: &mut Vec<u8>, tag: u16, typ: u16, count: u32, val: u32| {
        t.extend_from_slice(&tag.to_le_bytes());
        t.extend_from_slice(&typ.to_le_bytes());
        t.extend_from_slice(&count.to_le_bytes());
        t.extend_from_slice(&val.to_le_bytes());
    };
    t.extend_from_slice(&3u16.to_le_bytes());
    entry(&mut t, 0x010f, 2, make_b.len() as u32, make_off);
    entry(&mut t, 0x0110, 2, model_b.len() as u32, model_off);
    entry(&mut t, 0x8769, 4, 1, exif_off);
    t.extend_from_slice(&0u32.to_le_bytes());
    t.extend_from_slice(&1u16.to_le_bytes());
    entry(&mut t, 0x9003, 2, date_b.len() as u32, date_off);
    t.extend_from_slice(&0u32.to_le_bytes());
    t.extend_from_slice(&make_b);
    t.extend_from_slice(&model_b);
    t.extend_from_slice(&date_b);

    let mut app1 = b"Exif\0\0".to_vec();
    app1.extend_from_slice(&t);
    let mut out = vec![0xFF, 0xD8, 0xFF, 0xE1];
    out.extend_from_slice(&((app1.len() + 2) as u16).to_be_bytes());
    out.extend_from_slice(&app1);
    out.extend_from_slice(&plain[2..]);
    out
}

fn write(dir: &Path, name: &str, bytes: &[u8]) -> PathBuf {
    std::fs::create_dir_all(dir).unwrap();
    let p = dir.join(name);
    std::fs::write(&p, bytes).unwrap();
    p
}

fn copy_in<'a>(path: &'a Path, name: &'a str) -> Incoming<'a> {
    Incoming {
        path,
        original_name: name,
        source: "Card",
        fallback_time: None,
        expected_hash: None,
        transfer: Transfer::Copy,
    }
}

#[test]
fn files_land_in_the_layout_from_their_exif_date() {
    let (dir, lib) = lib();
    let src = write(
        &dir.path().join("card"),
        "IMG_0001.JPG",
        &jpeg_with_exif(1, "2024:05:17 14:03:22", "Apple", "iPhone 15 Pro"),
    );
    let Outcome::Imported { item } = lib.ingest(&copy_in(&src, "IMG_0001.JPG")).unwrap() else {
        panic!()
    };
    assert_eq!(item.rel_path, "2024/2024-05 May/IMG_0001.jpg");
    assert_eq!(item.camera.as_deref(), Some("iPhone 15 Pro"));
    assert_eq!(item.taken_at, "2024-05-17T14:03:22");
    assert!(lib.root().join("2024/2024-05 May/IMG_0001.jpg").exists());
    assert!(src.exists(), "a copy leaves the source alone");
}

#[test]
fn the_same_bytes_are_never_stored_twice() {
    let (dir, lib) = lib();
    let bytes = jpeg_with_exif(2, "2023:01:02 03:04:05", "Canon", "Canon EOS R6");
    let a = write(&dir.path().join("a"), "IMG_1.jpg", &bytes);
    let b = write(&dir.path().join("b"), "renamed copy.jpg", &bytes);
    assert!(matches!(
        lib.ingest(&copy_in(&a, "IMG_1.jpg")).unwrap(),
        Outcome::Imported { .. }
    ));
    let Outcome::Duplicate { existing } = lib.ingest(&copy_in(&b, "renamed copy.jpg")).unwrap()
    else {
        panic!()
    };
    assert_eq!(existing.original_name, "IMG_1.jpg");
    assert_eq!(lib.stats().unwrap().photos, 1);
    // Even a direct insert of the same hash is refused by the catalog.
    let again = lib.conn().execute(
        "INSERT INTO media(hash, quick, size, rel_path, original_name, kind, taken_at, source, imported_at)
         VALUES (?1, 'q', 1, 'x.jpg', 'x.jpg', 'photo', 't', 's', 't')",
        [&existing.hash],
    );
    assert!(again.is_err());
}

#[test]
fn different_photos_with_the_same_name_both_keep_their_place() {
    let (dir, lib) = lib();
    let a = write(
        &dir.path().join("a"),
        "IMG_1.jpg",
        &jpeg_with_exif(3, "2023:01:02 03:04:05", "", ""),
    );
    let b = write(
        &dir.path().join("b"),
        "IMG_1.jpg",
        &jpeg_with_exif(4, "2023:01:02 03:04:05", "", ""),
    );
    lib.ingest(&copy_in(&a, "IMG_1.jpg")).unwrap();
    let Outcome::Imported { item } = lib.ingest(&copy_in(&b, "IMG_1.jpg")).unwrap() else {
        panic!()
    };
    assert_eq!(item.rel_path, "2023/2023-01 January/IMG_1 (2).jpg");
}

#[test]
fn an_upload_resumes_after_a_lost_answer_and_rejects_damage() {
    let (_dir, lib) = lib();
    let bytes = jpeg_with_exif(5, "2022:08:09 10:11:12", "Google", "Pixel 8");
    let quick = hash::quick_of_bytes(&bytes);
    let new = NewUpload {
        client_key: "IMG.jpg|1|2",
        name: "IMG.jpg",
        size: bytes.len() as u64,
        last_modified: None,
        quick: &quick,
        device: "Pixel",
    };
    let up = lib.begin_upload(&new).unwrap();
    let (first, rest) = bytes.split_at(100);
    assert!(matches!(
        lib.write_chunk(&up.id, 0, first, "00"),
        Err(ChunkError::Damaged)
    ));
    assert_eq!(
        lib.write_chunk(&up.id, 0, first, &hash::hash_bytes(first))
            .unwrap(),
        100
    );
    // The phone never saw that answer and sends the chunk again.
    assert!(matches!(
        lib.write_chunk(&up.id, 0, first, &hash::hash_bytes(first)),
        Err(ChunkError::WrongOffset { received: 100 })
    ));
    // The page reloads: the same file picks up where it stopped.
    let again = lib.begin_upload(&new).unwrap();
    assert_eq!((again.id.as_str(), again.received), (up.id.as_str(), 100));
    lib.write_chunk(&up.id, 100, rest, &hash::hash_bytes(rest))
        .unwrap();
    let Outcome::Imported { item } = lib
        .finish_upload(&up.id, &hash::hash_bytes(&bytes))
        .unwrap()
    else {
        panic!()
    };
    assert_eq!(item.source, "Pixel");
    assert!(lib.open_uploads().unwrap().is_empty());
    assert!(lib.probably_known(bytes.len() as u64, &quick).unwrap());
}

#[test]
fn an_upload_whose_whole_file_hash_differs_is_not_stored() {
    let (_dir, lib) = lib();
    let bytes = jpeg_with_exif(6, "2022:08:09 10:11:12", "", "");
    let new = NewUpload {
        client_key: "k",
        name: "a.jpg",
        size: bytes.len() as u64,
        last_modified: None,
        quick: "q",
        device: "d",
    };
    let up = lib.begin_upload(&new).unwrap();
    lib.write_chunk(&up.id, 0, &bytes, &hash::hash_bytes(&bytes))
        .unwrap();
    let err = lib
        .finish_upload(&up.id, &hash::hash_bytes(b"something else"))
        .unwrap_err();
    assert!(err.downcast_ref::<CorruptFile>().is_some());
    assert_eq!(lib.stats().unwrap().photos, 0);
    assert_eq!(
        std::fs::read_dir(lib.root().join(".foto/incoming"))
            .unwrap()
            .count(),
        0
    );
}

#[test]
fn an_upload_survives_the_library_being_closed() {
    let dir = tempfile::tempdir().unwrap();
    let bytes = jpeg_with_exif(7, "2021:01:01 00:00:00", "", "");
    let new = NewUpload {
        client_key: "k",
        name: "a.jpg",
        size: bytes.len() as u64,
        last_modified: None,
        quick: "q",
        device: "d",
    };
    let id = {
        let lib = Library::open(dir.path()).unwrap();
        let up = lib.begin_upload(&new).unwrap();
        lib.write_chunk(&up.id, 0, &bytes[..50], &hash::hash_bytes(&bytes[..50]))
            .unwrap();
        up.id
    };
    let lib = Library::open(dir.path()).unwrap();
    let up = lib.begin_upload(&new).unwrap();
    assert_eq!((up.id, up.received), (id.clone(), 50));
    lib.write_chunk(&id, 50, &bytes[50..], &hash::hash_bytes(&bytes[50..]))
        .unwrap();
    assert!(matches!(
        lib.finish_upload(&id, &hash::hash_bytes(&bytes)).unwrap(),
        Outcome::Imported { .. }
    ));
}

#[test]
fn reorganize_moves_everything_to_the_new_layout() {
    let (dir, lib) = lib();
    for (i, d) in ["2024:05:17 14:03:22", "2024:06:01 08:00:00"]
        .iter()
        .enumerate()
    {
        let name = format!("P{i}.jpg");
        let src = write(
            &dir.path().join("card"),
            &name,
            &jpeg_with_exif(10 + i as u8, d, "Sony", "ILCE-7M3"),
        );
        lib.ingest(&copy_in(&src, &name)).unwrap();
    }
    let layout = Layout {
        folder: "{camera}/{year}".into(),
        file: "{date} {name}".into(),
    };
    assert_eq!(lib.plan_reorganize(&layout).unwrap().len(), 2);
    lib.reorganize(&layout, |_, _| {}).unwrap();
    assert!(lib
        .root()
        .join("Sony ILCE-7M3/2024/2024-05-17 P0.jpg")
        .exists());
    assert!(lib
        .root()
        .join("Sony ILCE-7M3/2024/2024-06-01 P1.jpg")
        .exists());
    assert!(
        !lib.root().join("2024").exists(),
        "empty old folders are removed"
    );
    assert!(lib.plan_reorganize(&layout).unwrap().is_empty());
    assert_eq!(lib.layout().unwrap(), layout);
}

#[test]
fn a_reorganize_cut_short_is_finished_on_the_next_open() {
    let dir = tempfile::tempdir().unwrap();
    {
        let lib = Library::open(dir.path()).unwrap();
        let src = write(
            &dir.path().join("card"),
            "A.jpg",
            &jpeg_with_exif(20, "2020:02:02 02:02:02", "", ""),
        );
        lib.ingest(&copy_in(&src, "A.jpg")).unwrap();
        // Simulate a crash after the journal entry and the rename, before the catalog update.
        let it = lib.list(0, 10).unwrap().remove(0);
        lib.conn()
            .execute(
                "INSERT INTO moves(media_id, from_rel, to_rel) VALUES (?1, ?2, 'moved/A.jpg')",
                params![it.id, it.rel_path],
            )
            .unwrap();
        std::fs::create_dir_all(dir.path().join("moved")).unwrap();
        std::fs::rename(lib.abs_path(&it), dir.path().join("moved/A.jpg")).unwrap();
    }
    let lib = Library::open(dir.path()).unwrap();
    assert_eq!(lib.list(0, 10).unwrap()[0].rel_path, "moved/A.jpg");
}

#[test]
fn scan_indexes_files_put_in_by_hand_and_reports_their_duplicates() {
    let (_dir, lib) = lib();
    let bytes = jpeg_with_exif(30, "2019:03:04 05:06:07", "", "");
    write(&lib.root().join("Holiday"), "beach.jpg", &bytes);
    write(&lib.root().join("Holiday/copy"), "beach again.jpg", &bytes);
    write(&lib.root().join("Holiday"), "notes.txt", b"hi");
    let r = lib.scan().unwrap();
    assert_eq!((r.indexed, r.duplicates.len(), r.skipped), (1, 1, 1));
    // A file moved by hand is followed, not lost.
    let it = lib.list(0, 1).unwrap().remove(0);
    std::fs::remove_file(lib.abs_path(&it)).unwrap();
    let r = lib.scan().unwrap();
    assert_eq!(r.already_known + r.indexed, 1);
    assert_eq!(lib.stats().unwrap().photos, 1);
}

#[test]
fn templates_are_checked_and_paths_are_safe_everywhere() {
    assert!(Layout {
        folder: "{yaer}".into(),
        file: "{name}".into()
    }
    .validate()
    .is_err());
    assert!(Layout {
        folder: "{year".into(),
        file: "{name}".into()
    }
    .validate()
    .is_err());
    assert!(Layout {
        folder: "../out".into(),
        file: "{name}".into()
    }
    .validate()
    .is_err());
    assert!(Layout {
        folder: "{year}".into(),
        file: "a/{name}".into()
    }
    .validate()
    .is_err());
    assert!(Layout::default().validate().is_ok());
    assert_eq!(template::sanitize("CON"), "_CON");
    assert_eq!(template::sanitize("a:b?c. "), "a_b_c");
    let fill = template::Fill {
        taken: NaiveDateTime::parse_from_str("2024-05-17T14:03:22", DATE_FMT).unwrap(),
        camera: Some("Cam/Era"),
        kind: MediaKind::Video,
        original_name: "VID.MOV",
        source: "Phone",
    };
    let l = Layout {
        folder: "{kind}/{camera}".into(),
        file: "{date}_{time}".into(),
    };
    assert_eq!(
        native_to_rel(&l.render(&fill)),
        "Videos/Cam_Era/2024-05-17_14-03-22.mov"
    );
}

#[test]
fn quick_fingerprint_matches_for_files_and_bytes() {
    let dir = tempfile::tempdir().unwrap();
    for len in [0usize, 10, 64 * 1024, 64 * 1024 + 1, 200_000] {
        let bytes: Vec<u8> = (0..len).map(|i| (i * 7 % 251) as u8).collect();
        let p = write(dir.path(), "f.bin", &bytes);
        assert_eq!(
            hash::quick_fingerprint(&p).unwrap(),
            hash::quick_of_bytes(&bytes),
            "len {len}"
        );
    }
}

#[test]
fn video_dates_come_from_the_mvhd_box() {
    let dir = tempfile::tempdir().unwrap();
    // ftyp, then moov { mvhd v0 with creation time 2024-01-01T00:00:00Z }.
    let created: u32 = (1_704_067_200u64 + 2_082_844_800) as u32;
    let mut mvhd = vec![0u8; 4];
    mvhd.extend_from_slice(&created.to_be_bytes());
    mvhd.extend_from_slice(&[0u8; 92]);
    let mut moov_payload = ((mvhd.len() + 8) as u32).to_be_bytes().to_vec();
    moov_payload.extend_from_slice(b"mvhd");
    moov_payload.extend_from_slice(&mvhd);
    let mut file = 16u32.to_be_bytes().to_vec();
    file.extend_from_slice(b"ftypisom\0\0\0\0");
    file.extend_from_slice(&((moov_payload.len() + 8) as u32).to_be_bytes());
    file.extend_from_slice(b"moov");
    file.extend_from_slice(&moov_payload);
    let p = write(dir.path(), "v.mp4", &file);
    let local = meta::read_mp4_created(&p).unwrap();
    let expected = chrono::DateTime::from_timestamp(1_704_067_200, 0)
        .unwrap()
        .with_timezone(&Local)
        .naive_local();
    assert_eq!(local, expected);
}

#[test]
fn thumbnails_are_made_for_photos() {
    let (dir, lib) = lib();
    let src = write(
        &dir.path().join("card"),
        "T.jpg",
        &jpeg_with_exif(40, "2020:01:01 00:00:00", "", ""),
    );
    let Outcome::Imported { item } = lib.ingest(&copy_in(&src, "T.jpg")).unwrap() else {
        panic!()
    };
    let t = lib.thumbnail(&item).unwrap();
    assert!(image::open(t).is_ok());
}

/// The phone web app computes the same fingerprint; web/tests/fingerprint.test.ts
/// checks the same bytes against the same value.
#[test]
fn quick_fingerprint_reference_value_shared_with_the_web_app() {
    let bytes: Vec<u8> = (0..200_000u32).map(|i| (i * 7 % 251) as u8).collect();
    assert_eq!(
        hash::quick_of_bytes(&bytes),
        "f25817aa166566f4b0fb7577ae2eefa52ceb392185721a146694cd23be237282"
    );
}

#[test]
fn a_device_import_skips_what_it_gave_before_and_survives_a_pulled_cable() {
    let (_dir, lib) = lib();
    let bytes = jpeg_with_exif(50, "2024:02:03 04:05:06", "Google", "Pixel 8");
    let f = devices::DeviceFile {
        device: "usb:pixel",
        key: "o1A",
        name: "PXL_1.jpg",
        size: bytes.len() as u64,
        modified: None,
        source: "Pixel 8 (USB)",
    };
    assert!(!lib.device_file_known("usb:pixel", "o1A", f.size).unwrap());
    // The cable comes out half-way: nothing is stored, nothing remembered.
    let mut half = std::io::Cursor::new(bytes[..bytes.len() / 2].to_vec());
    assert!(lib.import_from_device(&f, &mut half).is_err());
    assert!(!lib.device_file_known("usb:pixel", "o1A", f.size).unwrap());
    assert_eq!(
        std::fs::read_dir(lib.root().join(".foto/incoming"))
            .unwrap()
            .count(),
        0
    );
    let Outcome::Imported { item } = lib
        .import_from_device(&f, &mut std::io::Cursor::new(bytes.clone()))
        .unwrap()
    else {
        panic!()
    };
    assert_eq!(item.source, "Pixel 8 (USB)");
    assert!(lib.device_file_known("usb:pixel", "o1A", f.size).unwrap());
    // The same bytes from another device are a duplicate, and remembered for that device too.
    let g = devices::DeviceFile {
        device: "usb:other",
        key: "x",
        ..f.clone()
    };
    assert!(matches!(
        lib.import_from_device(&g, &mut std::io::Cursor::new(bytes))
            .unwrap(),
        Outcome::Duplicate { .. }
    ));
    assert!(lib.device_file_known("usb:other", "x", f.size).unwrap());
}

#[test]
fn a_watched_inbox_takes_files_in_and_removes_them() {
    let (dir, lib) = lib();
    let inbox = dir.path().join("Inbox");
    let p = write(
        &inbox,
        "IMG_7.jpg",
        &jpeg_with_exif(51, "2024:02:03 04:05:06", "", ""),
    );
    assert!(matches!(
        lib.import_watched("folder:inbox", &p, "IMG_7.jpg", "Bluetooth", true)
            .unwrap(),
        Outcome::Imported { .. }
    ));
    assert!(!p.exists());
    assert_eq!(lib.stats().unwrap().photos, 1);
}

#[test]
fn a_phone_gets_only_what_it_lacks_from_its_folders() {
    let (dir, lib) = lib();
    let mut stored = Vec::new();
    for (i, d) in [
        "2023:01:02 03:04:05",
        "2024:05:06 07:08:09",
        "2024:06:07 08:09:10",
    ]
    .iter()
    .enumerate()
    {
        let name = format!("P{i}.jpg");
        let src = write(
            &dir.path().join("card"),
            &name,
            &jpeg_with_exif(60 + i as u8, d, "", ""),
        );
        let Outcome::Imported { item } = lib.ingest(&copy_in(&src, &name)).unwrap() else {
            panic!()
        };
        stored.push(item);
    }
    // The phone gave us P1 earlier: it has it.
    let bytes = std::fs::read(lib.abs_path(&stored[1])).unwrap();
    let f = devices::DeviceFile {
        device: "wpd:iphone",
        key: "k1",
        name: "P1.jpg",
        size: bytes.len() as u64,
        modified: None,
        source: "iPhone",
    };
    lib.import_from_device(&f, &mut std::io::Cursor::new(bytes))
        .unwrap();

    let folders = lib.folders().unwrap();
    assert_eq!(folders.iter().find(|f| f.path == "2024").unwrap().count, 2);
    let set = phones::PhoneSet {
        device: "wpd:iphone".into(),
        name: "iPhone".into(),
        mode: "folder".into(),
        include: vec!["2024".into()],
        folder: None,
    };
    let missing = lib.missing_on_phone(&set).unwrap();
    assert_eq!(
        missing
            .iter()
            .map(|i| i.original_name.as_str())
            .collect::<Vec<_>>(),
        ["P2.jpg"]
    );

    let out = dir.path().join("For iPhone");
    let r = lib.fill_folder(&set, &out, |_, _| {}).unwrap();
    assert_eq!(r.added, 1);
    assert!(out.join("2024/2024-06 June/P2.jpg").exists());
    // Nothing left to add, and nothing was removed from the library.
    assert!(lib.missing_on_phone(&set).unwrap().is_empty());
    assert!(lib.abs_path(&stored[2]).exists());
    assert!(
        phones::included("2024/x.jpg", &["2024/".into()])
            && !phones::included("20245/x.jpg", &["2024".into()])
    );
}
