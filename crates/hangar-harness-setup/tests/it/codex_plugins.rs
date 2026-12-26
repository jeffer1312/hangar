use hangar_harness_setup::codex_setup::plugins::{self, Context, Runtime};
use std::path::Path;
struct NoExecution;
impl Runtime for NoExecution {
    async fn prepare(&self, _: &Path, _: &Path) -> Result<bool, String> {
        panic!("plugin fora do cache chegou à preparação do ECC")
    }
}
proptest::proptest! {
    #![proptest_config(proptest::test_runner::Config::with_cases(48))]
    #[test]
    fn codex_plugins_reject_outside_cache_before_mutation(name in "[a-zA-Z0-9_-]{1,60}") {
        let root=crate::physical_tempdir();let account=root.path().join("account");let outside=root.path().join(format!("outside-{name}"));
        std::fs::create_dir_all(account.join("plugins/cache")).unwrap();std::fs::create_dir(&outside).unwrap();
        let rt=tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let result=rt.block_on(plugins::adapt(&outside,&Context{account:&account,backups:&root.path().join("backups"),server:"/fixture/hangar-server",windows:false},|_|panic!("normalização fora do cache"),||panic!("alteração fora do cache"),&NoExecution));
        proptest::prop_assert_eq!(result,Err("Plugin fora do cache do Codex".into()));
        proptest::prop_assert!(!root.path().join("backups").exists());
    }
}
