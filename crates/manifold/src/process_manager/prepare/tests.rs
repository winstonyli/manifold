use super::super::fresh_socket_id;
use crate::store::model::{ActorId, NodeId};
use manifold_view_protocol::{frame_path, remove_unused_frame_files};

#[test]
fn fresh_socket_ids_differ_and_never_prefix_match_a_frame_file() {
    let tab = NodeId { actor: ActorId(1), counter: 7 };
    let (a, b) = (fresh_socket_id(tab), fresh_socket_id(tab));
    assert_ne!(a, b, "each spawn of one tab gets its own id");
    assert!(a.starts_with(&format!("{tab}-{}-", std::process::id())));
    // The fresh shape's frame file survives a removal by the bare tab id (`-g` must be followed by digits only)...
    let fresh = frame_path(&a, 0);
    std::fs::write(&fresh, b"x").unwrap();
    remove_unused_frame_files(&tab.to_string());
    assert!(fresh.exists(), "a removal by tab id took a fresh id's frame file");
    remove_unused_frame_files(&a);
    assert!(!fresh.exists());
    // ...and the tab-id shape WebKit's `ViewTab` uses is still removed by its own name.
    let webkit = frame_path("7", 0);
    std::fs::write(&webkit, b"x").unwrap();
    remove_unused_frame_files("7");
    assert!(!webkit.exists());
}
