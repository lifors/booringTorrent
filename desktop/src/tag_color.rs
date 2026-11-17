use std::hash::{BuildHasher, RandomState};

pub const COLORS: [([u8; 3], &str); 8] = [
    ([54, 140, 255], "Синий"),
    ([227, 164, 65], "Оранжевый"),
    ([164, 112, 226], "Фиолетовый"),
    ([61, 181, 105], "Зелёный"),
    ([225, 99, 120], "Розовый"),
    ([40, 169, 177], "Бирюзовый"),
    ([218, 82, 67], "Красный"),
    ([156, 166, 184], "Серый"),
];

pub fn fallback(name: &str) -> [u8; 3] {
    let hash = name.bytes().fold(0usize, |hash, byte| {
        hash.wrapping_mul(31).wrapping_add(byte as usize)
    });
    COLORS[hash % COLORS.len()].0
}

pub fn suggest(used: &[[u8; 3]]) -> [u8; 3] {
    let available: Vec<_> = COLORS
        .iter()
        .filter(|(rgb, _)| !used.contains(rgb))
        .collect();
    let random = RandomState::new().hash_one(()) as usize;
    if available.is_empty() {
        COLORS[random % COLORS.len()].0
    } else {
        available[random % available.len()].0
    }
}
