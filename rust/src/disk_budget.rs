//! Stateless policy in bytes. Supply fresh measurements for every decision.
//! None means that only a capacity-based diagnostic is possible.
pub(crate) fn watermarks(
    capacity: u64,
    burst: Option<u64>,
    jitter: Option<u64>,
) -> Option<(u64, u64)> {
    let percent = |n: u128| (u128::from(capacity) * n).div_ceil(100) as u64;
    let low = percent(3).max(burst.unwrap_or_default());
    let high = low.checked_add(percent(1).max(jitter.unwrap_or_default()))?;
    (low < high && high < capacity).then_some((low, high))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scales_with_capacity_and_observed_pressure() {
        assert_eq!(watermarks(100, None, None), Some((3, 4)));
        assert_eq!(watermarks(1000, None, None), Some((30, 40)));
        assert_eq!(watermarks(1000, Some(80), Some(25)), Some((80, 105)));
        assert_eq!(watermarks(101, None, None), Some((4, 6)));
        assert!(watermarks(u64::MAX, None, None).is_some());
        assert_eq!(watermarks(0, None, None), None);
        assert_eq!(watermarks(100, Some(99), None), None);
        assert_eq!(watermarks(100, Some(u64::MAX), Some(1)), None);
    }
}
