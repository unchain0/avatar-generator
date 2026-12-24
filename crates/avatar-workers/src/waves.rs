//! Batch scheduling: at most six upstream requests wait for a header at once.

use crate::contract::MAX_UPSTREAM_CONCURRENCY;

/// Splits `count` indices into waves of at most `max_concurrent`.
///
/// The caller awaits one wave before starting the next, so the number of
/// in-flight upstream requests is bounded by the wave size.
#[must_use]
pub fn waves(count: u32, max_concurrent: usize) -> Vec<Vec<u32>> {
    let width = max_concurrent.clamp(1, MAX_UPSTREAM_CONCURRENCY);
    if count == 0 {
        return Vec::new();
    }
    (0..count)
        .collect::<Vec<u32>>()
        .chunks(width)
        .map(<[u32]>::to_vec)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fifty_against_six_is_nine_waves_with_no_more_than_six_in_flight() {
        let waves = waves(50, 6);
        assert_eq!(
            waves.iter().map(Vec::len).collect::<Vec<_>>(),
            vec![6, 6, 6, 6, 6, 6, 6, 6, 2]
        );
        assert!(waves.iter().all(|wave| wave.len() <= 6));
        assert_eq!(
            waves.iter().flatten().copied().collect::<Vec<_>>(),
            (0..50).collect::<Vec<_>>()
        );
    }

    #[test]
    fn a_binding_can_lower_but_not_raise_the_ceiling() {
        assert_eq!(waves(5, 2).len(), 3);
        assert!(waves(20, 99).iter().all(|wave| wave.len() <= 6));
        assert_eq!(waves(3, 0).iter().map(Vec::len).sum::<usize>(), 3);
    }

    #[test]
    fn empty_batch_has_no_waves() {
        assert_eq!(waves(0, 6), [] as [std::vec::Vec<u32>; 0]);
    }
}
