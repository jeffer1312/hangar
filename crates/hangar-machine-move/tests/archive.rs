use std::fs;
use std::path::Path;

use hangar_machine_move::archive::{pack, pack_compressed, part_path, unpack, unpack_parts};

fn raw_entry(builder: &mut tar::Builder<fs::File>, name: &[u8], kind: tar::EntryType, link: Option<&[u8]>, data: &[u8]) {
    let mut header = tar::Header::new_old();
    header.as_old_mut().name[..name.len()].copy_from_slice(name);
    if let Some(link) = link { header.as_old_mut().linkname[..link.len()].copy_from_slice(link); }
    header.set_entry_type(kind);
    header.set_size(data.len() as u64);
    header.set_mode(0o644);
    header.set_cksum();
    builder.append(&header, data).unwrap();
}

fn malicious(path: &Path, name: &[u8], kind: tar::EntryType, link: Option<&[u8]>) {
    let mut builder = tar::Builder::new(fs::File::create(path).unwrap());
    raw_entry(&mut builder, b"ok.txt", tar::EntryType::Regular, None, b"ok");
    raw_entry(&mut builder, name, kind, link, b"evil");
    builder.into_inner().unwrap();
}

#[test]
fn pack_and_unpack_keep_the_bytes_and_hash_the_whole_file() {
    let root = tempfile::Builder::new().prefix("t3-archive").tempdir().unwrap();
    let bundle = root.path().join("repo.bundle");
    let jsonl = root.path().join("sid.jsonl");
    fs::write(&bundle, [0u8, 159, 146, 150, 255]).unwrap();
    fs::write(&jsonl, "{\"a\":1}\n").unwrap();
    let archive = root.path().join("package.tar");

    let packed = pack(&archive, &[("repo.bundle", &bundle), ("conversation/sub/sid.jsonl", &jsonl)]).unwrap();
    let raw = fs::read(&archive).unwrap();
    assert_eq!(packed.bytes, raw.len() as u64);
    assert_eq!(packed.sha256, hangar_core::ids::sha256_hex(&raw));

    let dest = root.path().join("out/dest");
    let files = unpack(&archive, &dest).unwrap();
    assert_eq!(files, ["repo.bundle", "conversation/sub/sid.jsonl"]);
    assert_eq!(fs::read(dest.join("repo.bundle")).unwrap(), [0u8, 159, 146, 150, 255]);
    assert_eq!(fs::read_to_string(dest.join("conversation/sub/sid.jsonl")).unwrap(), "{\"a\":1}\n");
}

#[test]
fn a_compressed_package_in_parts_comes_back_whole_and_a_broken_one_leaves_nothing() {
    let root = tempfile::Builder::new().prefix("t3-archive").tempdir().unwrap();
    let jsonl = root.path().join("sid.jsonl");
    let text: String = (0..4000).map(|n| format!("{{\"line\":{n}}}\n")).collect();
    fs::write(&jsonl, &text).unwrap();
    let archive = root.path().join("package.tar");
    let packed = pack_compressed(&archive, &[("conversation/sid.jsonl", &jsonl)]).unwrap();
    let raw = fs::read(&archive).unwrap();
    let sha = hangar_core::ids::sha256_hex(&raw);
    assert_eq!((packed.bytes, &packed.sha256), (raw.len() as u64, &sha));
    assert!(raw.len() < text.len());

    let parts = root.path().join("parts");
    fs::create_dir(&parts).unwrap();
    let chunks: Vec<&[u8]> = raw.chunks(raw.len() / 3 + 1).collect();
    for (n, chunk) in chunks.iter().enumerate() { fs::write(part_path(&parts, n as u32), chunk).unwrap(); }
    let count = chunks.len() as u32;
    let dest = root.path().join("out");
    assert_eq!(unpack_parts(&parts, count, &sha, &dest).unwrap(), ["conversation/sid.jsonl"]);
    assert_eq!(fs::read_to_string(dest.join("conversation/sid.jsonl")).unwrap(), text);

    let broken = root.path().join("broken");
    assert_eq!(unpack_parts(&parts, count, &"0".repeat(64), &broken).unwrap_err().code(), "machine_move_package_hash_mismatch");
    assert!(unpack_parts(&parts, count - 1, &sha, &broken).is_err(), "falta a última parte");
    fs::remove_file(part_path(&parts, 1)).unwrap();
    assert!(unpack_parts(&parts, count, &sha, &broken).is_err(), "falta uma do meio");
    let mut flipped = chunks[1].to_vec();
    let middle = flipped.len() / 2;
    flipped[middle] ^= 0xff;
    fs::write(part_path(&parts, 1), flipped).unwrap();
    assert!(unpack_parts(&parts, count, &sha, &broken).is_err(), "parte corrompida");
    assert!(!broken.exists());
}

#[test]
fn malicious_entries_are_refused_and_nothing_escapes() {
    let cases: [(&[u8], tar::EntryType, Option<&[u8]>); 6] = [
        (b"../evil.txt", tar::EntryType::Regular, None),
        (b"a/../../evil.txt", tar::EntryType::Regular, None),
        (b"/tmp/t3-evil-absolute.txt", tar::EntryType::Regular, None),
        (b"a\\..\\evil.txt", tar::EntryType::Regular, None),
        (b"link", tar::EntryType::Symlink, Some(b"../evil.txt")),
        (b"hard", tar::EntryType::Link, Some(b"ok.txt")),
    ];
    for (index, (name, kind, link)) in cases.into_iter().enumerate() {
        let root = tempfile::Builder::new().prefix("t3-archive").tempdir().unwrap();
        let archive = root.path().join("evil.tar");
        malicious(&archive, name, kind, link);
        let dest = root.path().join("out/dest");
        let error = unpack(&archive, &dest).unwrap_err();
        assert_eq!(error.code(), "machine_move_archive_unsafe_entry", "case {index}");
        assert!(!dest.exists(), "case {index}: partial folder left");
        assert!(!root.path().join("out/evil.txt").exists() && !root.path().join("evil.txt").exists(), "case {index}");
    }
    assert!(!Path::new("/tmp/t3-evil-absolute.txt").exists());
}

#[test]
fn pack_refuses_bad_names_and_non_regular_sources() {
    let root = tempfile::Builder::new().prefix("t3-archive").tempdir().unwrap();
    let file = root.path().join("f");
    fs::write(&file, "x").unwrap();
    let archive = root.path().join("p.tar");
    assert_eq!(pack(&archive, &[("../f", &file)]).unwrap_err().code(), "machine_move_archive_unsafe_entry");
    assert_eq!(pack(&archive, &[("dir", root.path())]).unwrap_err().code(), "machine_move_archive_unsafe_entry");
    #[cfg(unix)]
    {
        let link = root.path().join("link");
        std::os::unix::fs::symlink(&file, &link).unwrap();
        assert_eq!(pack(&archive, &[("link", &link)]).unwrap_err().code(), "machine_move_archive_unsafe_entry");
    }
    assert!(!archive.exists());
}
