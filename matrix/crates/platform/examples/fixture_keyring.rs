fn main() {
    assert!(std::env::var("CEREBRO_QA_DIR").is_ok());
    let entry = keyring::Entry::new("cerebro.fixture", "probe").expect("open");
    entry.set_password("synthetic-probe").expect("write");
    assert_eq!(entry.get_password().expect("read"), "synthetic-probe");
    entry.delete_credential().expect("cleanup");
}
