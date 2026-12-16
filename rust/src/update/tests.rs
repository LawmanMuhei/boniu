use super::*;
use std::{env, fs, io::Read};

#[test]
fn release_filters_version_channel_architecture_and_origin() {
    unsafe { RoInitialize(RO_INIT_MULTITHREADED).unwrap() };
    let url = "https://github.com/LawmanMuhei/boniu/releases/download/v99.5.1";
    let json = format!(
        r#"{{"tag_name":"v99.5.1","draft":false,"prerelease":false,"assets":[
        {{"name":"BoniuMoyu.exe","browser_download_url":"{url}/BoniuMoyu.exe"}},
        {{"name":"BoniuMoyu.exe.sha256","browser_download_url":"{url}/BoniuMoyu.exe.sha256"}},
        {{"name":"BoniuMoyu-x86.exe","browser_download_url":"{url}/BoniuMoyu-x86.exe"}},
        {{"name":"BoniuMoyu-x86.exe.sha256","browser_download_url":"{url}/BoniuMoyu-x86.exe.sha256"}}
    ]}}"#
    );
    let info = parse_release(json.as_bytes()).unwrap().unwrap();
    let asset = if cfg!(target_pointer_width = "32") {
        "BoniuMoyu-x86.exe"
    } else {
        "BoniuMoyu.exe"
    };
    assert_eq!(info.asset_url, format!("{url}/{asset}"));
    assert_eq!(info.hash_url, format!("{url}/{asset}.sha256"));
    assert_eq!(info.version.to_string(), "99.5.1");
    for ignored in [
        json.replace("99.5.1", CURRENT),
        json.replace("99.5.1", "1.10.1"),
        json.replace("draft\":false", "draft\":true"),
        json.replace("prerelease\":false", "prerelease\":true"),
    ] {
        assert!(parse_release(ignored.as_bytes()).unwrap().is_none());
    }
    for invalid in [
        json.replace(".sha256", ".wrong"),
        json.replace("LawmanMuhei", "other"),
        json.replace("https://github.com", "https://github.com.evil.example"),
        json.replace("99.5.1", "99.invalid"),
    ] {
        assert!(parse_release(invalid.as_bytes()).is_err());
    }
    assert_eq!(Version::parse("v2.10"), Some(Version(2, 10, 0)));
    assert_eq!(Version::parse("2.3.4.5"), None);
    unsafe { RoUninitialize() };
}

#[test]
fn checksums_executables_and_redirects() {
    let root = env::temp_dir().join(format!("BoniuVerify-{}", std::process::id()));
    fs::create_dir_all(&root).unwrap();
    let part = root.join("测试程序.part");
    fs::write(&part, b"abc").unwrap();
    let hash = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
    assert_eq!(verify::sha256(&part).unwrap(), hash);
    assert_eq!(
        verify::checksum(format!("{}  test.exe\r\n", hash.to_uppercase()).as_bytes()).unwrap(),
        hash
    );
    assert!(verify::checksum(format!("{hash}1").as_bytes()).is_err());
    assert!(verify::checksum(format!("file: {hash}").as_bytes()).is_err());
    let version = Version::parse(CURRENT).unwrap();
    assert!(verify::executable(&part, version, hash).is_err());
    fs::copy(env::current_exe().unwrap(), &part).unwrap();
    assert!(verify::executable(&part, version, hash).is_err());
    let own_hash = verify::sha256(&part).unwrap();
    verify::executable(&part, version, &own_hash).unwrap();
    assert!(verify::executable(&part, Version(99, 9, 9), &own_hash).is_err());
    fs::remove_file(part).unwrap();
    fs::remove_dir(root).unwrap();
    assert!(http::address("https://release-assets.githubusercontent.com/app?sig=abc%2B").is_ok());
    for bad in [
        "http://github.com/x",
        "https://github.com:80/x",
        "https://evilgithubusercontent.com/x",
        "https://x@github.com/x",
        "https://evil.test/a",
        "https://github.com/x\n",
    ] {
        assert!(http::address(bad).is_err());
    }
}

#[test]
fn transfer_rejects_oversize_truncation_and_disconnect() {
    for (limit, declared, success) in [
        (5, Some(5), true),
        (4, None, false),
        (4, Some(5), false),
        (6, Some(6), false),
    ] {
        let mut data = &b"abcde"[..];
        let mut out = Vec::new();
        let result = http::copy_limited(&mut out, limit, declared, None, |buffer| {
            data.read(buffer).map_err(|_| "read")
        });
        assert_eq!(result.is_ok(), success);
        assert!(out.len() <= limit);
    }
    assert!(http::copy_limited(&mut Vec::new(), 128, None, None, |_| Err("interrupted")).is_err());
}

#[test]
fn download_reports_completion_only_after_validated_eof() {
    for declared in [4, 5, 6] {
        let reports = std::cell::RefCell::new(Vec::new());
        let report = |_: String, percent| reports.borrow_mut().push(percent);
        let mut input = &b"abcde"[..];
        let result = http::copy_limited(&mut Vec::new(), 6, Some(declared), Some(&report), |buffer| {
            assert!(!reports.borrow().contains(&Some(100)));
            input.read(buffer).map_err(|_| "read")
        });
        assert_eq!(result.is_ok(), declared == 5);
        let history = reports.into_inner();
        assert_eq!(history.first(), Some(&Some(0)));
        assert_eq!(history.contains(&Some(100)), declared == 5);
        assert!(history.windows(2).all(|pair| pair[0] < pair[1]));
    }
}

#[test]
fn progress_finishes_once_and_missing_asset_clears_candidate() {
    let updates = Updates::default();
    updates.candidate.replace(Some(Candidate {
        version: Version(99, 1, 0),
        asset_url: String::new(),
        hash_url: String::new(),
    }));
    let (send, receive) = mpsc::channel();
    updates.task.replace(Some(receive));
    for percent in [5, 85] {
        let progress = Outcome::Progress(format!("{percent}%"), Some(percent));
        send.send(Ok(progress)).unwrap();
    }
    assert!(!updates.finish());
    assert_eq!(updates.progress(), Some(85));
    assert_eq!(updates.status(), "85%");
    assert!(!updates.finish());
    assert!(updates.busy());
    send.send(Err(http::MISSING)).unwrap();
    assert!(!updates.finish());
    assert_eq!(updates.status(), http::MISSING);
    assert_eq!(updates.progress(), None);
    assert!(!updates.available());
    assert!(!updates.busy());

    let (send, receive) = mpsc::channel();
    updates.task.replace(Some(receive));
    send.send(Ok(Outcome::Progress("100%".into(), Some(100))))
        .unwrap();
    send.send(Ok(Outcome::Ready)).unwrap();
    assert!(updates.finish());
    assert!(!updates.finish());
    assert!(!updates.busy());
}

#[test]
fn unconfirmed_start_restores_executable_and_settings() {
    let root = env::temp_dir().join(format!("Boniu 安装-{}", std::process::id()));
    fs::create_dir_all(&root).unwrap();
    let target = root.join("app.exe");
    let settings = root.join("settings.json");
    let last_good = root.join(crate::config::LAST_GOOD);
    let staged = root.join("app.part");
    fs::write(&target, b"old").unwrap();
    // Exercise each combination of existing files, then rotate backups and commit a healthy upgrade.
    for attempt in 0..7 {
        let token = format!("{attempt:032x}");
        let had_settings = attempt >= 2;
        let had_good = attempt == 1 || attempt >= 3;
        if had_settings {
            fs::write(&settings, b"settings").unwrap();
        }
        if had_good {
            fs::write(&last_good, b"backup").unwrap();
        }
        fs::write(&staged, b"new").unwrap();
        let healthy = attempt == 6;
        let result = install::replace_and_check(&root, &target, &staged, &token, || {
            assert_eq!(fs::read(&target).unwrap(), b"new");
            fs::write(&settings, b"migrated").unwrap();
            fs::write(&last_good, b"new backup").unwrap();
            healthy
        });
        assert_eq!(result.is_ok(), healthy);
        if healthy {
            assert_eq!(fs::read(&target).unwrap(), b"new");
            assert_eq!(fs::read(&settings).unwrap(), b"migrated");
            assert_eq!(fs::read(&last_good).unwrap(), b"new backup");
        } else {
            assert_eq!(fs::read(&target).unwrap(), b"old");
            assert_eq!(settings.exists(), had_settings);
            assert_eq!(last_good.exists(), had_good);
            if had_settings {
                assert_eq!(fs::read(&settings).unwrap(), b"settings");
            }
            if had_good {
                assert_eq!(fs::read(&last_good).unwrap(), b"backup");
                fs::remove_file(&last_good).unwrap();
            }
        }
        assert!(!staged.exists());
        assert!(!root.join(format!(".boniu-{token}.bak")).exists());
    }
    let backups = root.join("Backups");
    assert_eq!(fs::read_dir(&backups).unwrap().count(), 3);
    for backup in fs::read_dir(&backups).unwrap() {
        fs::remove_file(backup.unwrap().path()).unwrap();
    }
    fs::remove_dir(backups).unwrap();
    fs::remove_file(target).unwrap();
    fs::remove_file(settings).unwrap();
    fs::remove_file(last_good).unwrap();
    fs::remove_dir(root).unwrap();
}
