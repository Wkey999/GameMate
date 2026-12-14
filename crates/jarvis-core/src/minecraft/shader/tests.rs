use super::*;
use crate::tools::ActionGate;
const ZIP: &[u8] = b"PK\x03\x04synthetic";
pub(crate) fn fake(info: &Overview) -> Proposal {
    select(info,"abc","Demo",&json!([{"project_id":"abc","id":"ver","game_versions":["1.21.1"],"loaders":["iris"],"files":[{"primary":true,"filename":"Demo.zip","url":"https://cdn.modrinth.com/data/abc/versions/ver/Demo.zip","size":ZIP.len(),"hashes":{"sha512":format!("{:x}",Sha512::digest(ZIP)),"sha1":format!("{:x}",sha1::Sha1::digest(ZIP))}}]}])).unwrap()
}
#[tokio::test]
async fn fake_modrinth_filters_and_rejects_oversized_files() {
    let info = instance();
    let p=search_with(&info,"轻量",|url:Url|async move {
 assert_eq!(url.host_str(),Some("api.modrinth.com"));
 let args=url.query_pairs().collect::<std::collections::HashMap<_,_>>();
 if url.path()=="/v2/search" {
 assert_eq!(args["query"],"lightweight");
 assert!(args["facets"].contains("project_type:shader"));
 return Ok(json!({"hits":[{"project_type":"shader","project_id":"abc","title":"Demo"}]}))
 }
 assert_eq!(url.path(),"/v2/project/abc/version");
 assert_eq!(args["loaders"],r#"["iris"]"#);
 let valid=json!({"project_id":"abc","id":"ver","game_versions":["1.21.1"],"loaders":["iris"],"files":[{"filename":"Demo.zip","url":"https://cdn.modrinth.com/data/abc/versions/ver/Demo.zip","size":ZIP.len(),"hashes":{"sha512":format!("{:x}",Sha512::digest(ZIP))}}]});
 let mut wrong=valid.clone();wrong["game_versions"]=json!(["1.20.1"]);
 let mut engine=valid.clone();engine["loaders"]=json!(["optifine"]);
 let mut big=valid.clone();big["files"][0]["size"]=json!(LIMIT+1);
 let invalid=json!([big,wrong,engine]);
 assert!(select(&instance(),"abc","Demo",&invalid).is_none());
 Ok(json!([valid]))
 }).await.unwrap();
    assert_eq!(p.file, "Demo.zip");
}
fn instance() -> Overview {
    Overview {
        directory: "synthetic".into(),
        loader: "Fabric".into(),
        version: "1.21.1".into(),
        engine: "iris + sodium".into(),
        ..Default::default()
    }
}
#[test]
fn oculus_matches_iris_candidates_without_claiming_compatibility() {
    let mut i = instance();
    i.loader = "Forge".into();
    i.engine = "oculus + embeddium".into();
    assert_eq!(loaders(&i).unwrap(), ["iris"]);
    assert!(fake(&i).preview().contains("兼容性需进游戏确认"));
    i.engine = "embeddium".into();
    assert!(loaders(&i).unwrap_err().contains("Oculus"));
}
#[test]
fn urls_names_and_prerequisites_are_closed() {
    assert!(api_url("project/abc/version", &[]).is_ok());
    for invalid in [
        "../search",
        "https://api.modrinth.com:443/v2/search",
        "project/%2e%2e/version",
        "project/a/b/version",
    ] {
        assert!(api_url(invalid, &[]).is_err())
    }
    let base = "https://cdn.modrinth.com/data/abc/versions/ver/";
    assert!(valid_url(
        &format!("{base}Demo%20HD.zip"),
        "abc",
        "ver",
        "Demo HD.zip"
    ));
    for s in [
        "../d.zip",
        "..\\d.zip",
        "a.zip:bad",
        "C:abc.zip",
        "d.txt",
        "NUL.zip",
        "com1.zip",
        "con .a.zip",
        "a%2fb.zip",
        "a..zip",
        "a/b.zip",
        "a.zip?download",
        "a.zip.",
    ] {
        assert!(!filename(s), "{s}")
    }
    for s in [
        "https://cdn.modrinth.com:443/data/abc/versions/ver/Demo.zip",
        "http://cdn.modrinth.com/data/abc/versions/ver/Demo.zip",
        "https://cdn.modrinth.com@host/data/abc/versions/ver/Demo.zip",
        "https://cdn.modrinth.com/data/abc/versions/ver/../Demo.zip",
        "https://cdn.modrinth.com/data/abc/versions/ver/%2e%2e/Demo.zip",
        "https://cdn.modrinth.com/data/abc/versions/ver/Demo.zip#x",
    ] {
        assert!(!valid_url(s, "abc", "ver", "Demo.zip"))
    }
    let mut i = instance();
    i.engine = "sodium".into();
    assert!(loaders(&i).is_err());
    i.engine = "embeddium".into();
    assert!(loaders(&i).is_err());
}
#[test]
fn shared_l1_refusal_expiry_cancel_and_identity() {
    let mut gate = ActionGate::default();
    let i = instance();
    for (accept, identity, now, err) in [
        (false, "a", 20, false),
        (true, "b", 20, true),
        (true, "a", 120010, true),
    ] {
        let id = gate.register_shader(fake(&i), "a".into(), 10).unwrap();
        assert!(gate.register_shader(fake(&i), "a".into(), 11).is_err());
        let result = gate.take_shader(&id, accept, identity, now);
        assert_eq!(result.is_err(), err);
        assert!(result.ok().flatten().is_none());
        assert!(gate.pending().is_none());
    }
    let id = gate.register_shader(fake(&i), "a".into(), 10).unwrap();
    gate.cancel(&id).unwrap();
    assert!(gate.take_shader(&id, true, "a", 12).is_err());
}
#[test]
fn confirmed_bound_download_size_hash_and_no_overwrite() {
    let root = std::env::temp_dir().join(format!("gm221-shader-test-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let mut i = instance();
    i.directory = root.display().to_string();
    let mut gate = ActionGate::default();
    let id = gate.register_shader(fake(&i), "a".into(), 1).unwrap();
    let dir = root.join("shaderpacks");
    assert!(!dir.exists());
    let p = gate.take_shader(&id, true, "a", 2).unwrap().unwrap();
    assert!(gate.take_shader(&id, true, "a", 3).is_err());
    assert!(p.save(&i, &ZIP[..5], || true).is_err());
    let mut corrupt = ZIP.to_vec();
    corrupt[5] ^= 1;
    assert!(p.save(&i, &corrupt, || true).is_err());
    let mut changed = i.clone();
    changed.version = "1.20.1".into();
    assert!(p.save(&changed, ZIP, || true).is_err());
    changed.directory.push('x');
    changed.version = i.version.clone();
    assert!(p.save(&changed, ZIP, || true).is_err());
    assert!(!dir.exists());
    let calls = std::cell::Cell::new(0);
    assert!(
        p.save(&i, ZIP, || {
            calls.set(calls.get() + 1);
            calls.get() == 1
        })
        .is_err()
    );
    assert!(!dir.join("Demo.zip").exists());
    p.save(&i, ZIP, || true).unwrap();
    let file = dir.join("Demo.zip");
    assert_eq!(fs::read(&file).unwrap(), ZIP);
    fs::write(&file, b"existing").unwrap();
    assert!(p.save(&i, ZIP, || true).is_err());
    assert_eq!(fs::read(file).unwrap(), b"existing");
    fs::remove_dir_all(root).unwrap()
}

#[tokio::test]
async fn recommendation_does_not_send_local_data_and_failures_are_distinct(){
    let mut i=instance();
    i.name="私人实例".into();
    let missing=search_with(&i,"推荐",|url:Url|async move{
        let params=url.query_pairs().collect::<std::collections::HashMap<_,_>>();
        assert_eq!(params["query"],"");
        assert!(!url.as_str().contains("synthetic"));
        Ok(json!({"hits":[]}))
    }).await.unwrap_err();
    assert!(missing.contains("未查到"));
    assert_eq!(search_with(&i,"推荐",|_|async{Err(NETWORK)}).await.unwrap_err(),NETWORK);
    i.engine="embeddium".into();
    i.loader="Forge".into();
    assert!(search_with(&i,"推荐",|_|async{panic!("no API before prerequisites")}).await.unwrap_err().contains("Oculus"));
}
