//! The number of pull requests ready to merge, drawn on the tray icon. Many Linux panels show only the icon,
//! not a label next to it, so the number has to be part of the picture.

/// 3×5 digits, one row per line, the leftmost bit first.
const DIGITS: [[u8; 5]; 10] = [
    [0b111, 0b101, 0b101, 0b101, 0b111],
    [0b010, 0b110, 0b010, 0b010, 0b111],
    [0b111, 0b001, 0b111, 0b100, 0b111],
    [0b111, 0b001, 0b111, 0b001, 0b111],
    [0b101, 0b101, 0b111, 0b001, 0b001],
    [0b111, 0b100, 0b111, 0b001, 0b111],
    [0b111, 0b100, 0b111, 0b101, 0b111],
    [0b111, 0b001, 0b010, 0b010, 0b010],
    [0b111, 0b101, 0b111, 0b101, 0b111],
    [0b111, 0b101, 0b111, 0b001, 0b111],
];

/// The same blue as "ready" in the page.
const BLUE: [u8; 4] = [0x0a, 0x62, 0xcf, 0xff];
const WHITE: [u8; 4] = [0xff, 0xff, 0xff, 0xff];

/// A copy of the square RGBA icon with `count` in a blue circle at the bottom right. Up to 99.
pub fn draw(icon: &[u8], size: u32, count: usize) -> Vec<u8> {
    let mut out = icon.to_vec();
    if count == 0 || size < 16 {
        return out;
    }
    let size = size as i32;
    let mut put = |x: i32, y: i32, color: [u8; 4]| {
        if (0..size).contains(&x) && (0..size).contains(&y) {
            let i = ((y * size + x) * 4) as usize;
            out[i..i + 4].copy_from_slice(&color);
        }
    };
    let radius = size / 4;
    let (cx, cy) = (size - radius - 1, size - radius - 1);
    for y in cy - radius..=cy + radius {
        for x in cx - radius..=cx + radius {
            if (x - cx).pow(2) + (y - cy).pow(2) <= radius.pow(2) {
                put(x, y, BLUE);
            }
        }
    }
    let text: Vec<usize> = count.min(99).to_string().bytes().map(|b| (b - b'0') as usize).collect();
    let scale = (radius * 2 / 7).max(1);
    let gap = scale / 2 + 1;
    let width = text.len() as i32 * 3 * scale + (text.len() as i32 - 1) * gap;
    let (left, top) = (cx - width / 2, cy - 5 * scale / 2);
    for (n, digit) in text.iter().enumerate() {
        let x0 = left + n as i32 * (3 * scale + gap);
        for (row, bits) in DIGITS[*digit].iter().enumerate() {
            for col in 0..3 {
                if bits & (0b100 >> col) != 0 {
                    for dy in 0..scale {
                        for dx in 0..scale {
                            put(x0 + col * scale + dx, top + row as i32 * scale + dy, WHITE);
                        }
                    }
                }
            }
        }
    }
    out
}
