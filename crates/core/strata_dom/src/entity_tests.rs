use super::*;

#[test]
fn test_node_blueprint_entity_id_assignment_and_lookup() {
    let id1 = EntityId::new(101);
    let id2 = EntityId::new(102);

    let bp = NodeBlueprint::element_simple(
        Tag::Div,
        "container",
        vec![NodeBlueprint::element_simple(
            Tag::P,
            "child",
            vec![NodeBlueprint::text("Hello")],
        )
        .with_entity_id(id2)],
    )
    .with_entity_id(id1);

    assert_eq!(bp.entity_id(), Some(id1));
    let found1 = bp.find_by_entity_id(id1);
    assert!(found1.is_some());
    assert_eq!(found1.unwrap().entity_id(), Some(id1));

    let found2 = bp.find_by_entity_id(id2);
    assert!(found2.is_some());
    assert_eq!(found2.unwrap().entity_id(), Some(id2));

    assert!(bp.find_by_entity_id(EntityId::new(999)).is_none());
}

#[test]
fn test_ensure_entity_ids_preserves_flattening() {
    let mut tree = NodeBlueprint::element_simple(
        Tag::Div,
        "root",
        vec![NodeBlueprint::fragment(vec![
            NodeBlueprint::element_simple(Tag::Span, "first", vec![]),
            NodeBlueprint::element_simple(Tag::Span, "second", vec![]),
        ])],
    );

    tree.ensure_entity_ids();
    let root_id = tree.entity_id().unwrap();
    assert!(root_id.is_valid());

    let flat = tree.flatten_fragments();
    assert_eq!(flat.entity_id(), Some(root_id));

    if let NodeBlueprint::Element { children, .. } = &flat {
        assert_eq!(children.len(), 2);
        assert!(children[0].entity_id().is_some());
        assert!(children[1].entity_id().is_some());
        assert_ne!(children[0].entity_id(), children[1].entity_id());
    } else {
        panic!("Expected Element node");
    }
}

#[test]
fn test_10000_deep_node_blueprint_lookup_and_drop_on_1mb_stack() {
    std::thread::Builder::new()
        .name("dom-1mb-stack".to_string())
        .stack_size(1024 * 1024)
        .spawn(|| {
            let target_id = EntityId::new(777_777);
            let mut cur =
                NodeBlueprint::element_simple(Tag::Span, "leaf", vec![]).with_entity_id(target_id);
            for _ in 0..10_000 {
                cur = NodeBlueprint::element_simple(Tag::Div, "wrap", vec![cur]);
            }
            assert!(cur.find_by_entity_id(target_id).is_some());
            let path = cur
                .find_path_by_entity_id(target_id)
                .expect("deep path lookup must succeed");
            assert_eq!(path.len(), 10_000);
            drop(cur);
        })
        .expect("spawn 1MB thread")
        .join()
        .expect("10,000-deep NodeBlueprint lookup & drop must not overflow 1 MiB stack");
}

#[test]
fn test_dom_clipboard_fallback_roundtrip() {
    clear_system_clipboard_bridge();
    set_clipboard_text("strata clipboard payload");
    assert_eq!(
        get_clipboard_text().as_deref(),
        Some("strata clipboard payload")
    );
}
