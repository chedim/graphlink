//! The header of a peer pack (docs/c1f-layers.md in the membrane repository, "A peer pack"): the lines a peer reads from the pack it ships with its binary: `PACK`, `NS`, `IMPORT`, `EXPORT`.
//! Everything else in the pack (comments, storage lines, getters, setters) is the seat's to read, not the link's.
use graphlink_core::pack::{class_of, parse_header};

const PACK: &str = "-- a peer pack\nPACK os 1.2\nNS os\nIMPORT membrane 3\nIMPORT head 1\nVIRTUAL Host\nEXPORT Host\nEXPORT Process  -- one per line\nHost.shown getter: this.eid\n";

#[test]
fn the_header_names_the_pack_its_namespace_its_imports_and_its_exports() {
    let h = parse_header(PACK).unwrap();
    assert_eq!((h.name.as_str(), h.major, h.ns.as_deref()), ("os", 1, Some("os")));
    assert_eq!(h.imports, vec![("membrane".to_string(), 3), ("head".to_string(), 1)]);
    assert_eq!(h.exports, vec!["Host".to_string(), "Process".to_string()]);
    let info = h.info();
    assert_eq!((info.name.as_str(), info.major, info.imports.len()), ("os", 1, 2), "what the hello carries");
}

#[test]
fn a_header_that_is_not_one_is_refused_with_the_line() {
    for (text, want) in [("NS os\n", "PACK"), ("PACK p 1\nNS\n", "NS needs"), ("PACK p 1\nNS a\nNS b\n", "once"), ("PACK p 1\nEXPORT\n", "EXPORT needs"), ("PACK p 1\nEXPORT A B\n", "one class per line"),
                         ("PACK p 1\nIMPORT\n", "IMPORT needs"), ("PACK p x\n", "version")] {
        let e = parse_header(text).unwrap_err();
        assert!(e.contains(want), "{text:?}: {e}");
    }
}

#[test]
fn the_class_of_an_entity_id_is_the_word_after_the_namespace() {
    assert_eq!(class_of("os::Process:123@456"), "Process");
    assert_eq!(class_of("os.laptop::Host:main"), "Host");
    assert_eq!(class_of("Chat:main:message:1"), "Chat");
    assert_eq!(class_of("membrane::Chat:main"), "Chat");
}
