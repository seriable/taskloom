//! Fixed-before-run capacity input, shared byte-for-byte by SDK and App.
//! Synthetic 2D protocol coordinates, not a learned embedding/recall benchmark.
use taskloom::runtime::rag::{Document, WindowChunker};
pub const POINTS: usize = 12_001;
pub const MODEL: &str = "ann-uniform-angle-12001-v1";
pub const QUERY: &str = "uniform vector fixture 00000.";
pub fn vector(text: &str) -> Vec<f32> {
    let ordinal = text
        .trim()
        .strip_prefix("uniform vector fixture ")
        .and_then(|value| value.strip_suffix('.'))
        .and_then(|value| value.parse::<usize>().ok())
        .expect("exact uniform capacity fixture input");
    assert!(ordinal < POINTS);
    let angle = std::f64::consts::TAU * ordinal as f64 / POINTS as f64;
    vec![angle.cos() as f32, angle.sin() as f32]
}
pub fn document() -> Document {
    Document {
        id: "ann-uniform-capacity-v1".into(),
        title: "Fixed uniform ANN protocol capacity fixture".into(),
        source: "fixture:ann-uniform-angle-12001-v1".into(),
        text: (0..POINTS)
            .map(|number| format!("uniform vector fixture {number:05}.\n"))
            .collect(),
        metadata: Default::default(),
    }
}
pub fn chunker() -> WindowChunker {
    WindowChunker {
        max_chars: "uniform vector fixture 00000.\n".len(),
        overlap_chars: 0,
    }
}
