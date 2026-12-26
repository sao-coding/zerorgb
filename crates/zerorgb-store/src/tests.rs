use super::*;
use std::collections::HashMap;
use std::io::Write as _;
use std::path::Path;
use std::sync::{Arc, Mutex};
use zerorgb_core::transport::{HidDeviceInfo, I2cBusInfo, TransportInfo};

const MANIFEST: &str = r#"id = "community.test-kbd"
name = "Test keyboard"
version = "1.2.0"
api = "1"
license = "AGPL-3.0-or-later"
permissions = ["hid"]

[[match]]
vid = 0x3151
pid = 0x4010
interface = 2

[[match]]
vid = 0x1234
pid = "*"
usage_page = 0xFF00
"#;

fn write_plugin(root: &Path, dir: &str, manifest: &str) {
    let d = root.join(dir);
    std::fs::create_dir_all(d.join("locales")).unwrap();
    std::fs::create_dir_all(d.join("tests")).unwrap();
    std::fs::create_dir_all(d.join("tools")).unwrap();
    std::fs::write(d.join("plugin.toml"), manifest).unwrap();
    std::fs::write(d.join("main.luau"), "return {}\n").unwrap();
    std::fs::write(
        d.join("locales/en.json"),
        r#"{"plugin":{"name":"Test keyboard","description":"A test keyboard."}}"#,
    )
    .unwrap();
    std::fs::write(
        d.join("locales/zh-TW.json"),
        r#"{"plugin":{"name":"測試鍵盤"}}"#,
    )
    .unwrap();
    std::fs::write(d.join("tests/golden.txt"), "not packaged").unwrap();
    std::fs::write(d.join("tools/run.sh"), "not packaged").unwrap();
}

fn opts() -> BuildOptions {
    BuildOptions {
        base_url: "https://example.invalid/dl/".into(),
        generated_at: "2026-01-01T00:00:00Z".into(),
        default_min_app_version: "0.1.0".into(),
    }
}

fn built(root: &Path) -> BuiltIndex {
    build_index(root, &opts()).unwrap()
}

fn keypair() -> (minisign::KeyPair, String) {
    let kp =
        minisign::KeyPair::generate_unencrypted_keypair(minisign::KeyAlgorithm::Ed25519).unwrap();
    let b64 = kp.pk.to_base64();
    (kp, b64)
}

fn sign(kp: &minisign::KeyPair, bytes: &[u8]) -> String {
    minisign::sign(
        Some(&kp.pk),
        &kp.sk,
        std::io::Cursor::new(bytes),
        Some("test"),
        Some("test"),
    )
    .unwrap()
    .into_string()
}

fn hid(vid: u16, pid: u16, iface: i32, up: u16, serial: &str) -> TransportInfo {
    TransportInfo::Hid(HidDeviceInfo {
        path: format!("p-{vid:x}-{pid:x}-{iface}-{serial}"),
        vendor_id: vid,
        product_id: pid,
        usage_page: up,
        usage: 2,
        interface_number: iface,
        serial_number: Some(serial.into()),
        manufacturer: None,
        product: Some("Some Keyboard".into()),
    })
}

// ---- index ----------------------------------------------------------------------------------

#[test]
fn index_generation_is_deterministic_and_complete() {
    let a = tempfile::tempdir().unwrap();
    let b = tempfile::tempdir().unwrap();
    for root in [a.path(), b.path()] {
        write_plugin(root, "test-kbd", MANIFEST);
        write_plugin(
            root,
            "other",
            &MANIFEST
                .replace("community.test-kbd", "community.other")
                .replace("3151", "2222"),
        );
    }
    let (x, y) = (built(a.path()), built(b.path()));
    assert_eq!(index_to_bytes(&x.index), index_to_bytes(&y.index));
    assert_eq!(x.zips, y.zips, "zip bytes identical");
    assert_eq!(
        x.index
            .plugins
            .iter()
            .map(|p| p.id.as_str())
            .collect::<Vec<_>>(),
        ["community.other", "community.test-kbd"],
        "sorted by id"
    );
    let e = x
        .index
        .plugins
        .iter()
        .find(|p| p.id == "community.test-kbd")
        .unwrap();
    assert_eq!(e.version, "1.2.0");
    assert_eq!(e.permissions, ["hid"]);
    assert_eq!(e.matches.len(), 2);
    assert_eq!(e.min_app_version, "0.1.0");
    assert_eq!(
        e.url,
        "https://example.invalid/dl/community.test-kbd-1.2.0.zip"
    );
    assert_eq!(e.description["en"], "A test keyboard.");
    assert_eq!(e.names["zh-TW"], "測試鍵盤");
    let zip = &x
        .zips
        .iter()
        .find(|(n, _)| n == "community.test-kbd-1.2.0.zip")
        .unwrap()
        .1;
    assert_eq!(e.sha256, sha256_hex(zip));
    assert_eq!(e.size, zip.len() as u64);
    // tests/ and tools/ are not packaged.
    let files = collect_files(&a.path().join("test-kbd")).unwrap();
    let names: Vec<_> = files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(
        names,
        [
            "locales/en.json",
            "locales/zh-TW.json",
            "main.luau",
            "plugin.toml"
        ]
    );
    // The index round-trips.
    let parsed = parse_index(&index_to_bytes(&x.index)).unwrap();
    assert_eq!(parsed, x.index);
}

#[test]
fn min_app_version_field_overrides_the_default() {
    let a = tempfile::tempdir().unwrap();
    write_plugin(
        a.path(),
        "p",
        &MANIFEST.replace("api = \"1\"", "api = \"1\"\nmin_app_version = \"0.5.0\""),
    );
    assert_eq!(built(a.path()).index.plugins[0].min_app_version, "0.5.0");
}

#[test]
fn bad_plugin_ids_and_versions_are_rejected() {
    for bad in ["../evil", "a/b", ".hidden", "", "x y"] {
        assert!(!valid_plugin_id(bad), "{bad:?}");
    }
    assert!(valid_plugin_id("community.royuan-keyboard"));
    let a = tempfile::tempdir().unwrap();
    write_plugin(
        a.path(),
        "p",
        &MANIFEST.replace("community.test-kbd", "../evil"),
    );
    assert!(build_index(a.path(), &opts()).is_err());
    let b = tempfile::tempdir().unwrap();
    write_plugin(b.path(), "p", &MANIFEST.replace("1.2.0", "one"));
    assert!(build_index(b.path(), &opts()).is_err());
}

// ---- signature ------------------------------------------------------------------------------

#[test]
fn signature_ok_tampered_wrong_key_and_missing() {
    let root = tempfile::tempdir().unwrap();
    write_plugin(root.path(), "p", MANIFEST);
    let bytes = index_to_bytes(&built(root.path()).index);
    let (kp, pk) = keypair();
    let sig = sign(&kp, &bytes);
    assert!(verify_and_parse(&pk, &bytes, &sig).is_ok());
    // A whole .pub file is accepted as the key too.
    let pubfile = kp.pk.to_box().unwrap().into_string();
    assert!(verify_signature(&pubfile, &bytes, &sig).is_ok());

    let mut tampered = bytes.clone();
    let i = tampered.iter().position(|&b| b == b'1').unwrap();
    tampered[i] = b'2';
    assert!(matches!(
        verify_signature(&pk, &tampered, &sig),
        Err(StoreError::Signature(_))
    ));
    let (_, other_pk) = keypair();
    assert!(matches!(
        verify_signature(&other_pk, &bytes, &sig),
        Err(StoreError::Signature(_))
    ));
    assert!(verify_signature(&pk, &bytes, "").is_err());
    assert!(verify_signature(&pk, &bytes, "garbage").is_err());
    assert!(verify_signature("not a key", &bytes, &sig).is_err());
}

// ---- versions -------------------------------------------------------------------------------

#[test]
fn version_compare_and_bump_rule() {
    assert!(is_newer("0.2.0", "0.1.9"));
    assert!(is_newer("1.0.0", "1.0.0-rc.1"));
    assert!(is_newer("0.10.0", "0.9.0"), "numeric, not lexical");
    assert!(!is_newer("0.1.0", "0.1.0"));
    assert!(!is_newer("0.0.9", "0.1.0"));
    assert!(!is_newer("garbage", "0.1.0"));

    let root = tempfile::tempdir().unwrap();
    write_plugin(root.path(), "p", MANIFEST);
    let prev = built(root.path()).index;
    assert!(
        check_version_bumps(&prev, &prev).is_empty(),
        "unchanged is fine"
    );

    // Files changed, version not.
    std::fs::write(
        root.path().join("p/main.luau"),
        "return { changed = true }\n",
    )
    .unwrap();
    let cur = built(root.path()).index;
    let errs = check_version_bumps(&prev, &cur);
    assert_eq!(errs.len(), 1);
    assert!(errs[0].contains("community.test-kbd"));

    // Bumped: fine. Went backwards: error. New plugin: fine.
    write_plugin(root.path(), "p", &MANIFEST.replace("1.2.0", "1.3.0"));
    let bumped = built(root.path()).index;
    assert_eq!(
        check_version_bumps(&prev, &bumped),
        [] as [std::string::String; 0]
    );
    write_plugin(root.path(), "p", &MANIFEST.replace("1.2.0", "1.1.0"));
    let back = built(root.path()).index;
    assert_eq!(check_version_bumps(&prev, &back).len(), 1);
    let empty = Index {
        schema: 1,
        generated_at: String::new(),
        plugins: vec![],
        items: vec![],
    };
    assert_eq!(
        check_version_bumps(&empty, &cur),
        [] as [std::string::String; 0]
    );
}

// ---- install: checksum + traversal ------------------------------------------------------------

fn entry_for(root: &Path) -> (IndexEntry, Vec<u8>) {
    let b = built(root);
    (b.index.plugins[0].clone(), b.zips[0].1.clone())
}

#[test]
fn install_checks_size_and_sha256() {
    let src = tempfile::tempdir().unwrap();
    write_plugin(src.path(), "p", MANIFEST);
    let (entry, zip) = entry_for(src.path());
    let data = tempfile::tempdir().unwrap();
    let (plugins, tmp) = (data.path().join("plugins"), data.path().join("tmp"));

    // Same size, different bytes -> sha mismatch.
    let mut bad = zip.clone();
    let last = bad.len() - 30;
    bad[last] ^= 0xFF;
    let e = install_package(&entry, &bad, &plugins, &tmp, "1").unwrap_err();
    assert!(matches!(e, StoreError::Checksum(_)), "{e}");
    // Wrong size.
    let mut longer = zip.clone();
    longer.push(0);
    assert!(matches!(
        install_package(&entry, &longer, &plugins, &tmp, "1"),
        Err(StoreError::Checksum(_))
    ));
    assert!(
        !plugins.join("community.test-kbd").exists(),
        "nothing installed"
    );

    install_package(&entry, &zip, &plugins, &tmp, "1").unwrap();
    assert!(plugins.join("community.test-kbd/plugin.toml").is_file());
    assert!(plugins.join("community.test-kbd/main.luau").is_file());
    // Reinstall replaces atomically and leaves no temp dirs behind.
    install_package(&entry, &zip, &plugins, &tmp, "1").unwrap();
    assert_eq!(std::fs::read_dir(&tmp).unwrap().count(), 0);
}

#[test]
fn install_validates_manifest_against_the_entry() {
    let src = tempfile::tempdir().unwrap();
    write_plugin(src.path(), "p", MANIFEST);
    let (entry, zip) = entry_for(src.path());
    let data = tempfile::tempdir().unwrap();
    let (plugins, tmp) = (data.path().join("plugins"), data.path().join("tmp"));
    // The host speaks another API.
    assert!(matches!(
        install_package(&entry, &zip, &plugins, &tmp, "2"),
        Err(StoreError::Incompatible(_))
    ));
    // The index claims another id / version than the package holds.
    for (mutate, what) in [
        (
            Box::new(|e: &mut IndexEntry| e.id = "community.other".into())
                as Box<dyn Fn(&mut IndexEntry)>,
            "id",
        ),
        (
            Box::new(|e: &mut IndexEntry| e.version = "9.9.9".into()),
            "version",
        ),
    ] {
        let mut e = entry.clone();
        mutate(&mut e);
        let err = install_package(&e, &zip, &plugins, &tmp, "1").unwrap_err();
        assert!(matches!(err, StoreError::Package(_)), "{what}: {err}");
    }
    assert!(!plugins.exists() || std::fs::read_dir(&plugins).unwrap().count() == 0);
}

fn zip_with(entries: &[(&str, &[u8])], symlinks: &[(&str, &str)]) -> Vec<u8> {
    let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let o = zip::write::SimpleFileOptions::default();
    for (n, d) in entries {
        w.start_file(*n, o).unwrap();
        w.write_all(d).unwrap();
    }
    for (n, t) in symlinks {
        w.add_symlink(*n, *t, o).unwrap();
    }
    w.finish().unwrap().into_inner()
}

#[test]
fn zip_traversal_absolute_and_symlinks_are_rejected() {
    let data = tempfile::tempdir().unwrap();
    let base = data.path().join("x/y");
    let manifest = MANIFEST.as_bytes();
    let cases: Vec<(&str, Vec<u8>)> = vec![
        (
            "parent dir",
            zip_with(&[("plugin.toml", manifest), ("../evil.txt", b"x")], &[]),
        ),
        (
            "deep parent dir",
            zip_with(&[("a/../../evil.txt", b"x")], &[]),
        ),
        ("absolute", zip_with(&[("/abs.txt", b"x")], &[])),
        ("drive", zip_with(&[("C:/abs.txt", b"x")], &[])),
        ("backslash", zip_with(&[("..\\evil.txt", b"x")], &[])),
        (
            "symlink",
            zip_with(&[("plugin.toml", manifest)], &[("link", "/etc/passwd")]),
        ),
    ];
    for (what, zip) in cases {
        let dest = base.join(what.replace(' ', "_"));
        std::fs::create_dir_all(&dest).unwrap();
        let err = extract_zip(&zip, &dest).unwrap_err();
        assert!(matches!(err, StoreError::Package(_)), "{what}: {err}");
    }
    assert!(!data.path().join("evil.txt").exists());
    assert!(!data.path().join("x/evil.txt").exists());
    assert!(!base.join("evil.txt").exists());
    // And through the full install path (sha computed over the evil zip, so only the traversal
    // check can stop it).
    let evil = zip_with(&[("plugin.toml", manifest), ("../evil.txt", b"x")], &[]);
    let src = tempfile::tempdir().unwrap();
    write_plugin(src.path(), "p", MANIFEST);
    let (mut entry, _) = entry_for(src.path());
    entry.sha256 = sha256_hex(&evil);
    entry.size = evil.len() as u64;
    let plugins = data.path().join("plugins");
    let err = install_package(&entry, &evil, &plugins, &data.path().join("tmp"), "1").unwrap_err();
    assert!(matches!(err, StoreError::Package(_)));
    assert!(!plugins.join("community.test-kbd").exists());
}

#[test]
fn uninstall_only_touches_the_appdata_plugin_folder() {
    let data = tempfile::tempdir().unwrap();
    let plugins = data.path().join("plugins");
    std::fs::create_dir_all(plugins.join("a")).unwrap();
    std::fs::write(data.path().join("keep.txt"), "x").unwrap();
    assert!(matches!(
        uninstall_package(&plugins, "../keep.txt"),
        Err(StoreError::NotFound(_))
    ));
    assert!(matches!(
        uninstall_package(&plugins, "missing"),
        Err(StoreError::NotFound(_))
    ));
    uninstall_package(&plugins, "a").unwrap();
    assert!(!plugins.join("a").exists());
    assert!(data.path().join("keep.txt").exists());
}

// ---- recommendations -------------------------------------------------------------------------

#[test]
fn recommendation_matching() {
    let src = tempfile::tempdir().unwrap();
    write_plugin(src.path(), "p", MANIFEST);
    let entry = built(src.path()).index.plugins[0].clone();
    // vid/pid + interface 2.
    assert!(rule_matches(
        &entry.matches[0],
        &hid(0x3151, 0x4010, 2, 0xFF02, "a")
    ));
    assert!(
        !rule_matches(&entry.matches[0], &hid(0x3151, 0x4010, 0, 0xFF02, "a")),
        "interface"
    );
    assert!(
        !rule_matches(&entry.matches[0], &hid(0x3151, 0x4011, 2, 0xFF02, "a")),
        "pid"
    );
    assert!(
        !rule_matches(&entry.matches[0], &hid(0x3152, 0x4010, 2, 0xFF02, "a")),
        "vid"
    );
    // pid "*" needs the usage page.
    assert!(rule_matches(
        &entry.matches[1],
        &hid(0x1234, 0xBEEF, 0, 0xFF00, "a")
    ));
    assert!(!rule_matches(
        &entry.matches[1],
        &hid(0x1234, 0xBEEF, 0, 0x0001, "a")
    ));
    // A rule for HID never matches an I2C bus.
    let i2c = TransportInfo::I2c(I2cBusInfo {
        path: "i2c".into(),
        adapter: "nvapi".into(),
        port: 1,
        vendor_id: 0x3151,
        product_id: 0x4010,
        subsystem_vendor_id: 1,
        subsystem_product_id: 2,
        product: None,
    });
    assert!(!rule_matches(&entry.matches[0], &i2c));

    // Several interfaces of one keyboard count once; a second keyboard counts too.
    let present = vec![
        hid(0x3151, 0x4010, 2, 0xFF02, "A"),
        hid(0x3151, 0x4010, 2, 0xFF02, "A"),
        hid(0x3151, 0x4010, 2, 0xFF02, "B"),
        hid(0x9999, 0x0001, 0, 1, "Z"),
    ];
    let hints = matching_devices(&entry, &present);
    assert_eq!(hints.len(), 2);
    assert_eq!(hints[0].name, "Some Keyboard");
    assert_eq!((hints[0].vid, hints[0].pid), (0x3151, 0x4010));
    assert_eq!(
        matching_devices(&entry, &[hid(0x9999, 1, 0, 1, "Z")]),
        [] as [recommend::DeviceHint; 0]
    );

    // Recommendations: matched + not installed (or broken) + compatible. Never installed ones.
    let index = Index {
        schema: 1,
        generated_at: String::new(),
        plugins: vec![entry.clone()],
        items: vec![],
    };
    let views = |loaded: &[LoadedPlugin], app: &str, api: &str| {
        entry_views(&index, loaded, &present, app, api)
    };
    assert_eq!(recommendations(&views(&[], "0.1.0", "1")).len(), 1);
    let loaded = |ok: bool, v: &str| LoadedPlugin {
        id: entry.id.clone(),
        version: v.into(),
        path: "p".into(),
        ok,
    };
    assert_eq!(
        recommendations(&views(&[loaded(true, "1.2.0")], "0.1.0", "1")),
        [] as [store::Recommendation; 0]
    );
    assert_eq!(
        recommendations(&views(&[loaded(false, "1.2.0")], "0.1.0", "1")).len(),
        1,
        "broken"
    );
    assert!(
        recommendations(&views(&[], "0.0.1", "1")).is_empty(),
        "app too old"
    );
    assert!(recommendations(&views(&[], "0.1.0", "2")).is_empty(), "api");
    // No device present -> nothing to recommend.
    let none = entry_views(&index, &[], &[], "0.1.0", "1");
    assert_eq!(recommendations(&none), [] as [store::Recommendation; 0]);
    // Updates: older installed version only.
    assert_eq!(
        updates(&views(&[loaded(true, "1.0.0")], "0.1.0", "1")).len(),
        1
    );
    assert_eq!(
        updates(&views(&[loaded(true, "1.2.0")], "0.1.0", "1")),
        [] as [store::UpdateInfo; 0]
    );
}

// ---- store: refresh / cache / install over a mock network -----------------------------------

#[derive(Clone, Default)]
struct Net(Arc<Mutex<HashMap<String, Vec<u8>>>>);

impl Fetch for Net {
    fn get(&self, url: &str, max: u64) -> Result<Vec<u8>, StoreError> {
        let b = self
            .0
            .lock()
            .unwrap()
            .get(url)
            .cloned()
            .ok_or_else(|| StoreError::Network(format!("404 {url}")))?;
        if b.len() as u64 > max {
            return Err(StoreError::Network("too large".into()));
        }
        Ok(b)
    }
}

fn setup(pubkey: &str) -> (tempfile::TempDir, Store, Net) {
    let dir = tempfile::tempdir().unwrap();
    let net = Net::default();
    let cfg = StoreConfig {
        data_dir: dir.path().to_path_buf(),
        store_dir: dir.path().join("store"),
        plugins_dir: dir.path().join("plugins"),
        widgets_dir: dir.path().join("widgets"),
        designs_dir: dir.path().join("designs"),
        exe_plugins_dir: Some(dir.path().join("exe/plugins")),
        pubkey: pubkey.to_owned(),
        app_version: "0.1.0".into(),
        supported_api: "1".into(),
        built_in_widgets: vec![],
        built_in_designs: vec![],
    };
    (dir, Store::with_fetch(cfg, Box::new(net.clone())), net)
}

fn publish(net: &Net, kp: &minisign::KeyPair, root: &Path, base: &str) -> Index {
    let b = build_index(
        root,
        &BuildOptions {
            base_url: base.into(),
            ..opts()
        },
    )
    .unwrap();
    let bytes = index_to_bytes(&b.index);
    let mut m = net.0.lock().unwrap();
    m.insert(DEFAULT_INDEX_URL.into(), bytes.clone());
    m.insert(
        format!("{DEFAULT_INDEX_URL}.minisig"),
        sign(kp, &bytes).into_bytes(),
    );
    for (n, z) in b.zips {
        m.insert(format!("{base}/{n}"), z);
    }
    b.index
}

#[test]
fn store_refresh_install_uninstall_and_offline_cache() {
    let src = tempfile::tempdir().unwrap();
    write_plugin(src.path(), "p", MANIFEST);
    let (kp, pk) = keypair();
    let (dir, store, net) = setup(&pk);
    let index = publish(&net, &kp, src.path(), "https://dl.invalid/x");

    // Nothing cached yet: install needs a refresh first.
    assert!(matches!(
        store.install("community.test-kbd"),
        Err(StoreError::NotFound(_))
    ));
    let loaded = store.refresh().unwrap();
    assert!(!loaded.from_cache && loaded.error.is_none());
    assert_eq!(loaded.index, index);
    assert!(dir.path().join("store/index.json").is_file());

    let rec = store.install("community.test-kbd").unwrap();
    assert_eq!(
        (rec.version.as_str(), rec.source.as_str()),
        ("1.2.0", "store")
    );
    assert!(dir
        .path()
        .join("plugins/community.test-kbd/plugin.toml")
        .is_file());
    let recorded = store.records();
    assert_eq!(recorded.len(), 1);
    assert_ne!(recorded[0].installed_at, "");
    assert!(matches!(
        store.install("nope"),
        Err(StoreError::NotFound(_))
    ));

    // Source classification.
    let p = dir
        .path()
        .join("plugins/community.test-kbd")
        .to_string_lossy()
        .into_owned();
    let bundled = dir
        .path()
        .join("exe/plugins/royuan")
        .to_string_lossy()
        .into_owned();
    let loaded_plugins = [
        LoadedPlugin {
            id: "community.test-kbd".into(),
            version: "1.2.0".into(),
            path: p,
            ok: true,
        },
        LoadedPlugin {
            id: "royuan".into(),
            version: "1".into(),
            path: bundled,
            ok: true,
        },
        LoadedPlugin {
            id: "hand".into(),
            version: "1".into(),
            path: dir
                .path()
                .join("plugins/hand")
                .to_string_lossy()
                .into_owned(),
            ok: true,
        },
    ];
    let v = store.installed_views(&loaded_plugins);
    assert_eq!(v[0].source, Source::Store);
    assert!(v[0].can_uninstall);
    assert_eq!(v[1].source, Source::Bundled);
    assert!(!v[1].can_uninstall);
    assert_eq!(v[2].source, Source::Local);
    assert!(!v[2].can_uninstall);

    // Offline: the cached (verified) index is used and the error is reported.
    net.0.lock().unwrap().clear();
    let off = store.refresh().unwrap();
    assert!(off.from_cache && off.error.is_some());
    assert_eq!(off.index, index);

    // Uninstall removes the folder and the record, nothing else.
    store.uninstall("community.test-kbd").unwrap();
    assert!(!dir.path().join("plugins/community.test-kbd").exists());
    assert_eq!(store.records(), [] as [install::InstalledRecord; 0]);
    assert!(matches!(
        store.uninstall("community.test-kbd"),
        Err(StoreError::NotFound(_))
    ));
}

#[test]
fn unsigned_or_wrongly_signed_index_is_rejected_and_never_cached() {
    let src = tempfile::tempdir().unwrap();
    write_plugin(src.path(), "p", MANIFEST);
    let (kp, pk) = keypair();
    let (evil, _) = keypair();
    let (dir, store, net) = setup(&pk);
    publish(&net, &evil, src.path(), "https://dl.invalid/x");
    assert!(matches!(store.refresh(), Err(StoreError::Signature(_))));
    assert!(!dir.path().join("store/index.json").exists());

    // Missing signature file.
    publish(&net, &kp, src.path(), "https://dl.invalid/x");
    net.0
        .lock()
        .unwrap()
        .remove(&format!("{DEFAULT_INDEX_URL}.minisig"));
    assert!(matches!(store.refresh(), Err(StoreError::Signature(_))));

    // A good cache survives a bad (tampered) refresh and is reported as such.
    publish(&net, &kp, src.path(), "https://dl.invalid/x");
    store.refresh().unwrap();
    net.0
        .lock()
        .unwrap()
        .get_mut(DEFAULT_INDEX_URL)
        .unwrap()
        .push(b' ');
    let r = store.refresh().unwrap();
    assert!(r.from_cache);
    assert!(r.error.unwrap().contains("signature"));

    // A tampered cache file is not trusted.
    std::fs::write(dir.path().join("store/index.json"), b"{}").unwrap();
    assert!(store.cached_index().is_none());
}

#[test]
fn placeholder_key_means_not_configured() {
    let (_dir, store, _net) = setup(PUBKEY_PLACEHOLDER);
    assert!(matches!(store.refresh(), Err(StoreError::NotConfigured)));
    assert!(matches!(store.install("x"), Err(StoreError::NotConfigured)));
}

#[test]
fn install_refuses_incompatible_entries_and_tampered_downloads() {
    let src = tempfile::tempdir().unwrap();
    write_plugin(
        src.path(),
        "p",
        &MANIFEST.replace("api = \"1\"", "api = \"1\"\nmin_app_version = \"9.0.0\""),
    );
    let (kp, pk) = keypair();
    let (_dir, store, net) = setup(&pk);
    publish(&net, &kp, src.path(), "https://dl.invalid/x");
    store.refresh().unwrap();
    assert!(matches!(
        store.install("community.test-kbd"),
        Err(StoreError::Incompatible(_))
    ));

    // Compatible entry, but the download is not what the signed index says.
    let src2 = tempfile::tempdir().unwrap();
    write_plugin(src2.path(), "p", MANIFEST);
    publish(&net, &kp, src2.path(), "https://dl.invalid/x");
    store.refresh().unwrap();
    {
        let mut m = net.0.lock().unwrap();
        let z = m
            .get_mut("https://dl.invalid/x/community.test-kbd-1.2.0.zip")
            .unwrap();
        let n = z.len() - 40;
        z[n] ^= 0x55;
    }
    assert!(matches!(
        store.install("community.test-kbd"),
        Err(StoreError::Checksum(_))
    ));
    assert_eq!(store.records(), [] as [install::InstalledRecord; 0]);
}

#[test]
fn settings_default_and_roundtrip() {
    let (_dir, store, _net) = setup("k");
    let s = store.settings();
    assert!(s.check_updates_on_startup && s.auto_check_app_updates && s.index_url.is_none());
    assert_eq!(store.index_url(), DEFAULT_INDEX_URL);
    store
        .save_settings(&StoreSettings {
            check_updates_on_startup: false,
            index_url: Some("https://mirror.invalid/index.json".into()),
            auto_check_app_updates: true,
        })
        .unwrap();
    assert!(!store.settings().check_updates_on_startup);
    assert_eq!(store.index_url(), "https://mirror.invalid/index.json");
    assert!(store
        .save_settings(&StoreSettings {
            index_url: Some("ftp://x".into()),
            ..StoreSettings::default()
        })
        .is_err());
}

// ---- Phase E: mixed-kind index, widgets, designs, dependencies, local protection -------------

fn write_widget(root: &Path, id: &str, version: &str) {
    let d = root.join(id);
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(
        d.join("widget.json"),
        serde_json::json!({
            "id": id,
            "name": format!("Widget {id}"),
            "author": "zerorgb",
            "version": version,
            "license": "MIT",
            "default_size": { "w": 240, "h": 160 },
            "min_size": { "w": 120, "h": 80 },
            "tags": ["card"],
            "min_app_version": "0.1.0"
        })
        .to_string(),
    )
    .unwrap();
    std::fs::write(
        d.join("widget.html"),
        "<div>{{ cpu.temp.value | default('--') }}</div>",
    )
    .unwrap();
    std::fs::write(d.join("style.css"), "div { color: #fff; }").unwrap();
}

fn write_design(root: &Path, id: &str, version: &str, widget_id: &str) {
    let d = root.join(id);
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(
        d.join("design.json"),
        serde_json::json!({
            "id": id,
            "name": format!("Design {id}"),
            "author": "zerorgb",
            "version": version,
            "license": "MIT",
            "targets": [{ "width": 1920, "height": 480 }, { "aspect": "wide" }],
            "background_color": "#050a18",
            "widgets": [
                {
                    "x": 0.1, "y": 0.1, "w": 0.4, "h": 0.8,
                    "kind": { "type": "html", "widget": widget_id, "version": "1.0.0", "params": {} }
                }
            ]
        })
        .to_string(),
    )
    .unwrap();
}

fn publish_full(
    net: &Net,
    kp: &minisign::KeyPair,
    plugins: Option<&Path>,
    widgets: Option<&Path>,
    designs: Option<&Path>,
    base: &str,
) -> Index {
    let b = build_full_index(
        plugins,
        widgets,
        designs,
        &std::collections::BTreeMap::new(),
        &BuildOptions {
            base_url: base.into(),
            ..opts()
        },
    )
    .unwrap();
    let bytes = index_to_bytes(&b.index);
    let mut m = net.0.lock().unwrap();
    m.insert(DEFAULT_INDEX_URL.into(), bytes.clone());
    m.insert(
        format!("{DEFAULT_INDEX_URL}.minisig"),
        sign(kp, &bytes).into_bytes(),
    );
    for (n, z) in b.zips {
        m.insert(format!("{base}/{n}"), z);
    }
    for (n, p) in b.previews {
        m.insert(format!("{base}/{n}"), p);
    }
    b.index
}

#[test]
fn mixed_kind_index_parsing_and_legacy_compatibility() {
    /// Exact shape of the released v0.1/v0.2 `Index` before Phase E (no `items`, no `kind`).
    #[derive(serde::Deserialize)]
    struct LegacyIndex {
        schema: u32,
        generated_at: String,
        plugins: Vec<IndexEntry>,
    }

    let plugins_dir = tempfile::tempdir().unwrap();
    let widgets_dir = tempfile::tempdir().unwrap();
    let designs_dir = tempfile::tempdir().unwrap();
    write_plugin(plugins_dir.path(), "p", MANIFEST);
    write_widget(widgets_dir.path(), "stat-card", "1.0.0");
    write_design(designs_dir.path(), "wide-dash", "1.0.0", "stat-card");

    let built = build_full_index(
        Some(plugins_dir.path()),
        Some(widgets_dir.path()),
        Some(designs_dir.path()),
        &std::collections::BTreeMap::new(),
        &opts(),
    )
    .unwrap();
    let bytes = index_to_bytes(&built.index);

    // 1. Released parser ignores `items` (widgets/designs) and keeps only plugins.
    let legacy: LegacyIndex = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(legacy.schema, 1);
    assert_ne!(legacy.generated_at, "");
    assert_eq!(legacy.plugins.len(), 1);
    assert_eq!(legacy.plugins[0].id, "community.test-kbd");

    // 2. Current parser preserves plugins, widgets, designs AND ignores unknown future kinds.
    let mut raw: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    raw["items"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({
            "kind": "shader_pack",
            "id": "future-thing",
            "version": "1.0.0",
            "extra_field": [1, 2, 3]
        }));
    let mixed_bytes = serde_json::to_vec(&raw).unwrap();
    let parsed = parse_index(&mixed_bytes).unwrap();
    assert_eq!(parsed.plugins.len(), 1);
    assert_eq!(parsed.widgets().count(), 1);
    assert_eq!(parsed.designs().count(), 1);
    assert_eq!(parsed.widgets().next().unwrap().id, "stat-card");
    assert_eq!(parsed.designs().next().unwrap().id, "wide-dash");
}

#[test]
fn widget_and_design_install_dependency_update_uninstall_and_local_protection() {
    let plugins_dir = tempfile::tempdir().unwrap();
    let widgets_dir = tempfile::tempdir().unwrap();
    let designs_dir = tempfile::tempdir().unwrap();
    write_plugin(plugins_dir.path(), "p", MANIFEST);
    write_widget(widgets_dir.path(), "dep-card", "1.0.0");
    write_widget(widgets_dir.path(), "local-card", "1.0.0");
    write_design(designs_dir.path(), "my-dash", "1.0.0", "dep-card");
    write_design(designs_dir.path(), "local-dash", "1.0.0", "local-card");

    let (kp, pk) = keypair();
    let (dir, store, net) = setup(&pk);

    // Pre-seed `local-card` on disk without a store record -> must be classified Local and never overwritten.
    let local_widget_dir = dir.path().join("widgets/local-card");
    std::fs::create_dir_all(&local_widget_dir).unwrap();
    std::fs::write(
        local_widget_dir.join("widget.html"),
        "<div>CUSTOM LOCAL</div>",
    )
    .unwrap();
    std::fs::write(
        local_widget_dir.join("widget.json"),
        br#"{"id":"local-card","name":"My Local Card","version":"0.9.0","license":"MIT"}"#,
    )
    .unwrap();

    publish_full(
        &net,
        &kp,
        Some(plugins_dir.path()),
        Some(widgets_dir.path()),
        Some(designs_dir.path()),
        "https://dl.invalid/x",
    );
    let loaded = store.refresh().unwrap();

    // Local widget is marked Local and update_available is false even though store has 1.0.0 > 0.9.0.
    let w_views = store.widget_views(&loaded.index);
    let local_view = w_views.iter().find(|w| w.entry.id == "local-card").unwrap();
    assert_eq!(local_view.source, Some(Source::Local));
    assert!(!local_view.update_available);

    // Direct store install refuses to overwrite a Local widget.
    assert!(matches!(
        store.install_widget("local-card"),
        Err(StoreError::Package(_))
    ));
    assert_eq!(
        std::fs::read_to_string(local_widget_dir.join("widget.html")).unwrap(),
        "<div>CUSTOM LOCAL</div>"
    );

    // Installing `my-dash` also installs its dependency `dep-card`.
    let outcome = store.install_design("my-dash").unwrap();
    assert_eq!(outcome.design.id, "my-dash");
    assert_eq!(outcome.installed_widgets, ["dep-card"]);
    assert_eq!(outcome.skipped_local_widgets.len(), 0);
    assert!(dir.path().join("designs/my-dash/design.json").is_file());
    assert!(dir.path().join("widgets/dep-card/widget.html").is_file());

    // Installing `local-dash` (which depends on `local-card`) installs the design and skips overwriting `local-card`.
    let outcome2 = store.install_design("local-dash").unwrap();
    assert_eq!(outcome2.installed_widgets.len(), 0);
    assert_eq!(outcome2.skipped_local_widgets, ["local-card"]);
    assert_eq!(
        std::fs::read_to_string(local_widget_dir.join("widget.html")).unwrap(),
        "<div>CUSTOM LOCAL</div>"
    );

    // Publish v1.1.0 for `dep-card` and `my-dash`: updates appear and install cleanly.
    write_widget(widgets_dir.path(), "dep-card", "1.1.0");
    write_design(designs_dir.path(), "my-dash", "1.1.0", "dep-card");
    publish_full(
        &net,
        &kp,
        Some(plugins_dir.path()),
        Some(widgets_dir.path()),
        Some(designs_dir.path()),
        "https://dl.invalid/x",
    );
    let loaded2 = store.refresh().unwrap();
    let view = store.view(&loaded2, &[], &[]);
    assert!(view.updates.iter().any(|u| u.kind == PackageKind::Widget
        && u.id == "dep-card"
        && u.available_version == "1.1.0"));
    assert!(view.updates.iter().any(|u| u.kind == PackageKind::Design
        && u.id == "my-dash"
        && u.available_version == "1.1.0"));
    assert!(!view.updates.iter().any(|u| u.id == "local-card"));

    store.install_design("my-dash").unwrap();
    let rec_w = store.widget_views(&loaded2.index);
    let dep_v = rec_w.iter().find(|w| w.entry.id == "dep-card").unwrap();
    assert_eq!(dep_v.installed_version.as_deref(), Some("1.1.0"));
    assert!(!dep_v.update_available);

    // Uninstall store-installed widget and design; local widget cannot be uninstalled through store.
    assert!(matches!(
        store.uninstall_widget("local-card"),
        Err(StoreError::NotFound(_))
    ));
    assert!(local_widget_dir.is_dir());

    store.uninstall_design("my-dash").unwrap();
    assert!(!dir.path().join("designs/my-dash").exists());
    store.uninstall_widget("dep-card").unwrap();
    assert!(!dir.path().join("widgets/dep-card").exists());
}

#[test]
fn widget_and_design_version_bump_rule() {
    let widgets_dir = tempfile::tempdir().unwrap();
    let designs_dir = tempfile::tempdir().unwrap();
    write_widget(widgets_dir.path(), "card", "1.0.0");
    write_design(designs_dir.path(), "dash", "1.0.0", "card");

    let prev = build_full_index(
        None,
        Some(widgets_dir.path()),
        Some(designs_dir.path()),
        &std::collections::BTreeMap::new(),
        &opts(),
    )
    .unwrap()
    .index;
    assert_eq!(check_version_bumps(&prev, &prev).len(), 0);

    // Modify widget html without bumping version -> error.
    std::fs::write(
        widgets_dir.path().join("card/widget.html"),
        "<div>changed</div>",
    )
    .unwrap();
    let cur = build_full_index(
        None,
        Some(widgets_dir.path()),
        Some(designs_dir.path()),
        &std::collections::BTreeMap::new(),
        &opts(),
    )
    .unwrap()
    .index;
    let errs = check_version_bumps(&prev, &cur);
    assert_eq!(errs.len(), 1);
    assert!(errs[0].contains("widget card"));

    // Bump version -> ok.
    write_widget(widgets_dir.path(), "card", "1.0.1");
    let bumped = build_full_index(
        None,
        Some(widgets_dir.path()),
        Some(designs_dir.path()),
        &std::collections::BTreeMap::new(),
        &opts(),
    )
    .unwrap()
    .index;
    assert_eq!(check_version_bumps(&prev, &bumped).len(), 0);
}
