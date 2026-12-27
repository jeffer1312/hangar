use hangar_accounts_service::accounts::environment::AccountEnvironment;
use hangar_harness_setup::codex_setup::{skills,files};
use serde_json::json;
proptest::proptest!{
 #![proptest_config(proptest::test_runner::Config::with_cases(48))]
 #[test]
 fn codex_service_skills_manifest_paths_do_not_remove_external_files(relative in "[a-z./]{0,24}"){
  let temp=tempfile::tempdir().unwrap();let home=temp.path().join("home");let account=home.join(".codex");let source=home.join(".claude/skills/source");std::fs::create_dir_all(&source).unwrap();std::fs::write(source.join("SKILL.md"),b"source").unwrap();
  let destination=account.join("skills/source");std::fs::create_dir_all(&destination).unwrap();let external=account.join("sentinel");std::fs::write(&external,b"personal").unwrap();
  let mut entries=serde_json::Map::new();entries.insert(relative,json!(files::hash(b"personal")));
  let registry=json!({"source":{"path":destination,"mode":"copy","files":entries}});
  let env=AccountEnvironment::from_pairs([("HOME",home.to_string_lossy().into_owned()),("USERPROFILE",home.to_string_lossy().into_owned())]);
  let _=skills::reconcile(&env,&account,&temp.path().join("repo"),&json!({}),&registry,&home.join("backups"),false,&mut skills::Disk);
  proptest::prop_assert_eq!(std::fs::read(external).unwrap(),b"personal");
 }
}

struct Skills { _root: tempfile::TempDir, home: std::path::PathBuf, account: std::path::PathBuf }
impl Skills {
 fn new()->Self{let root=crate::physical_tempdir();let home=root.path().join("home");let account=home.join(".codex");std::fs::create_dir_all(&account).unwrap();Self{_root:root,home,account}}
 fn put(&self,path:&str,data:&[u8]){let path=self.home.join(path);std::fs::create_dir_all(path.parent().unwrap()).unwrap();std::fs::write(path,data).unwrap();}
 fn reconcile(&self,registry:&serde_json::Value)->serde_json::Value{
  let env=AccountEnvironment::from_pairs([("HOME",self.home.to_string_lossy().into_owned()),("USERPROFILE",self.home.to_string_lossy().into_owned())]);
  skills::reconcile(&env,&self.account,&self.home.join("repo"),&json!({}),registry,&self.home.join("backups"),false,&mut skills::Disk).unwrap()
 }
 fn warnings(&self)->Vec<String>{self.reconcile(&json!({}))["warnings"].as_array().unwrap().iter().map(|w|hangar_harness_setup::codex_setup::messages::serialize(w)["codigo"].as_str().unwrap().to_owned()).collect()}
}
/// Os dois atalhos levam à mesma pasta: não há o que comparar, e o link de dentro dela faria a leitura falhar.
#[cfg(unix)]
#[test]
fn a_skill_linked_from_both_places_is_not_compared_with_itself() {
 let skills=Skills::new();skills.put("projects/one/SKILL.md",b"one");skills.put("projects/shared/a.txt",b"a");
 std::os::unix::fs::symlink(skills.home.join("projects/shared"),skills.home.join("projects/one/shared")).unwrap();
 for root in [".claude/skills",".agents/skills"]{std::fs::create_dir_all(skills.home.join(root)).unwrap();std::os::unix::fs::symlink(skills.home.join("projects/one"),skills.home.join(root).join("one")).unwrap();}
 assert_eq!(skills.warnings(),Vec::<String>::new());
}
#[test]
fn skills_differ_by_their_own_files_and_not_by_installed_dependencies() {
 let skills=Skills::new();let long=vec![b'x';200*1024];let mut changed=long.clone();*changed.last_mut().unwrap()=b'y';
 for root in [".claude/skills",".agents/skills"]{skills.put(&format!("{root}/one/SKILL.md"),b"one");skills.put(&format!("{root}/one/data.bin"),&long);}
 skills.put(".claude/skills/one/node_modules/.cache/webpack/pack",b"cache");
 assert_eq!(skills.warnings(),Vec::<String>::new());
 // Mesmo tamanho e diferença só no último byte.
 skills.put(".agents/skills/one/data.bin",&changed);
 assert_eq!(skills.warnings(),["aviso_skill_agents_difere"]);
}
/// A cópia feita por uma versão anterior tem o cache no registro, igual ou já refeito por quem rodou a skill.
#[test]
fn a_cache_copied_before_leaves_without_backup_or_warning() {
 let skills=Skills::new();skills.put(".claude/skills/one/SKILL.md",b"one");
 let destination=skills.account.join("skills").join("one");let cache=destination.join("node_modules").join(".cache");std::fs::create_dir_all(&cache).unwrap();
 for name in ["same","rebuilt"]{std::fs::write(cache.join(name),"cache").unwrap();}
 let files=json!({"node_modules/.cache/same":hangar_harness_setup::codex_setup::files::hash(b"cache"),"node_modules/.cache/rebuilt":"outro"});
 let report=skills.reconcile(&json!({"one":{"path":destination,"mode":"copy","files":files}}));
 assert_eq!(report["warnings"],json!([]));
 assert_eq!(report["manifest"]["one"]["files"].as_object().unwrap().keys().collect::<Vec<_>>(),["SKILL.md"]);
 assert!(!cache.join("same").exists()&&!cache.join("rebuilt").exists());
 assert!(!skills.home.join("backups").exists());
}
#[test]
fn a_copied_skill_brings_its_dependencies_without_their_cache() {
 let skills=Skills::new();
 for (path,data) in [("SKILL.md","one"),("node_modules/pkg/index.js","code"),("node_modules/.cache/webpack/pack","cache")]{skills.put(&format!(".claude/skills/one/{path}"),data.as_bytes());}
 let destination=skills.account.join("skills").join("one");std::fs::create_dir_all(&destination).unwrap();
 let report=skills.reconcile(&json!({"one":{"path":destination,"mode":"copy","files":{}}}));
 let files:Vec<_>=report["manifest"]["one"]["files"].as_object().unwrap().keys().cloned().collect();
 assert_eq!(files,["SKILL.md","node_modules/pkg/index.js"]);
 assert_eq!(std::fs::read(destination.join("node_modules/pkg/index.js")).unwrap(),b"code");
 assert!(!destination.join("node_modules/.cache").exists());
}
