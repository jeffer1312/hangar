//! Monta ou remascara um par de prints na pasta das fixtures do nativo, com a mesma conta do servidor.
//! `pair <raiz> <sessão> <id> <url> <criado_ms> <antes.png> <depois.png>`
//! `mask <raiz> <sessão> <id> <máscaras em JSON>`
use hangar_visual::Store;

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let store = Store::new(a[2].clone().into());
    let pair = match a[1].as_str() {
        "pair" => {
            store.save(&a[3], &a[4], "before", &std::fs::read(&a[7]).expect("antes")).expect("gravar antes");
            store.save(&a[3], &a[4], "after", &std::fs::read(&a[8]).expect("depois")).expect("gravar depois");
            store.complete(&a[3], &a[4], &a[5], "auto", a[6].parse().expect("criado_ms"), store.life(&a[3])).expect("par")
        }
        "mask" => store.set_masks(&a[3], &a[4], serde_json::from_str(&a[5]).expect("máscaras")).expect("máscaras"),
        other => panic!("modo desconhecido: {other}"),
    };
    println!("{}", serde_json::to_string(&pair).expect("json"));
}
