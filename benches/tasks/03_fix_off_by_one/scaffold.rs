/// Split `data` into chunks of at most `n` elements each.
/// Returns a Vec of Vecs. The last chunk may be smaller than `n`.
///
/// # Panics
/// Panics if `n` is 0.
pub fn chunk_vec<T: Clone>(data: &[T], n: usize) -> Vec<Vec<T>> {
    assert!(n > 0, "chunk size must be > 0");

    let mut result = Vec::new();
    let mut i = 1; // BUG: should start at 0
    while i < data.len() {
        let end = if i + n > data.len() {
            data.len()
        } else {
            i + n - 1 // BUG: should be i + n
        };
        result.push(data[i..end].to_vec());
        i = end; // BUG: with the wrong end above, this causes skipping
    }
    result
}
