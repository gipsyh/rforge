use std::path::PathBuf;

fn counter_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join("examples/counter/counter.sv")
}

#[test]
fn counter_lowers_to_ir() {
    let module = rforge::lower_file(counter_path(), "counter").unwrap();

    assert_eq!(module.name, "counter");
    assert_eq!(
        module
            .signals
            .iter()
            .filter(|signal| signal.kind == rforge::ir::SignalKind::Input)
            .count(),
        2
    );
    assert_eq!(
        module
            .signals
            .iter()
            .filter(|signal| signal.kind == rforge::ir::SignalKind::Reg)
            .count(),
        1
    );
    assert_eq!(module.processes.len(), 1);
    assert_eq!(module.assertions.len(), 5);
}

#[test]
fn counter_synthesizes_btor() {
    let btor = rforge::synthesize_file(counter_path(), "counter").unwrap();
    let text = btor.to_string();

    assert_eq!(btor.input.len(), 2);
    assert_eq!(btor.latch.len(), 1);
    assert_eq!(btor.next.len(), 1);
    assert_eq!(btor.bad.len(), 5);
    assert!(text.contains("state"));
    assert!(text.contains("next"));
    assert!(text.contains("bad"));
}
