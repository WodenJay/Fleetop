pub fn columns(devices: usize, container_width: f32) -> usize {
    match devices {
        4 | 8 if container_width <= 520. => 2,
        8 if container_width <= 930. => 4,
        n => n.max(1),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn columns_follow_the_card_container_not_the_window() {
        assert_eq!(columns(8, 931.), 8);
        assert_eq!(columns(8, 930.), 4);
        assert_eq!(columns(8, 521.), 4);
        assert_eq!(columns(8, 520.), 2);
        assert_eq!(columns(4, 520.), 2);
        assert_eq!(columns(1, 520.), 1);
    }
}
