#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_even_chunks() {
        assert_eq!(
            chunk_vec(&[1, 2, 3, 4, 5, 6], 2),
            vec![vec![1, 2], vec![3, 4], vec![5, 6]]
        );
    }

    #[test]
    fn test_uneven_chunks() {
        assert_eq!(
            chunk_vec(&[1, 2, 3, 4, 5], 2),
            vec![vec![1, 2], vec![3, 4], vec![5]]
        );
    }

    #[test]
    fn test_chunk_size_larger_than_data() {
        assert_eq!(chunk_vec(&[1, 2, 3], 10), vec![vec![1, 2, 3]]);
    }

    #[test]
    fn test_single_element_chunks() {
        assert_eq!(
            chunk_vec(&[1, 2, 3], 1),
            vec![vec![1], vec![2], vec![3]]
        );
    }

    #[test]
    fn test_empty_input() {
        let empty: &[i32] = &[];
        let result: Vec<Vec<i32>> = chunk_vec(empty, 3);
        assert!(result.is_empty());
    }

    #[test]
    fn test_single_element() {
        assert_eq!(chunk_vec(&[42], 5), vec![vec![42]]);
    }

    #[test]
    #[should_panic(expected = "chunk size must be > 0")]
    fn test_zero_chunk_size() {
        chunk_vec(&[1, 2], 0);
    }
}
