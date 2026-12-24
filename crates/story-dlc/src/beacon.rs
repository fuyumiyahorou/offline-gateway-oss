//! Original demo artwork. Rasterize at build time without fonts or private assets.
use std::io::Write;
fn pixel(x: i32, y: i32) -> [u8; 4] {
    let dx = (x - 225).abs();
    let dy = (y - 67).abs();
    let edge = (119 - 2 * dy).min(447 - 2 * dx - dy);
    if edge < 0 {
        return [0; 4];
    }
    if edge < 5 {
        return [235, 199, 132, 255];
    }
    let u = (x - 88).abs();
    let v = y - 47;
    if (43..=50).contains(&y) && u < 6 {
        return [255, 253, 211, 255];
    }
    if (34..=42).contains(&y) && u <= y - 32
        || (43..=51).contains(&y) && u <= 7
        || (52..=100).contains(&y) && u <= 6 + (y - 52) / 8
        || y >= 95 + u / 5 && u < 50
    {
        return [7, 23, 45, 255];
    }
    if x < 155 && y < 86 && u * u + (y - 58).pow(2) < 36 * 36 {
        return [255, 216, 156, 255];
    }
    if (165..=407).contains(&x) && (46..=87).contains(&y) {
        let glyphs = [
            [30, 17, 17, 30, 17, 17, 30],
            [31, 16, 16, 30, 16, 16, 31],
            [14, 17, 17, 31, 17, 17, 17],
            [15, 16, 16, 16, 16, 16, 15],
            [14, 17, 17, 17, 17, 17, 14],
            [17, 25, 25, 21, 19, 19, 17],
        ];
        let col = (x - 165) % 41 / 6;
        if col < 5 && glyphs[((x - 165) / 41) as usize][((y - 46) / 6) as usize] & (16 >> col) != 0
        {
            return [255, 243, 209, 255];
        }
    }
    if (169..=398).contains(&x) && matches!(y, 33 | 100) {
        return [204, 178, 128, 255];
    }
    if x > 150 {
        return [10, 29 + (y / 7) as u8, 53 + (y / 5) as u8, 255];
    }
    if y > 76 + (x / 17 % 2) * 4 {
        let light = if (x + 3 * y) % 41 < 17 && y % 6 == 0 {
            27
        } else {
            0
        };
        return [9, 41 + light, 68 + light, 255];
    }
    if x > 96 && v.abs() * 6 < x - 90 {
        return [255, 229, 181, 255];
    }
    [22 + (y / 2) as u8, 56 + y as u8, 89 + y as u8, 255]
}
fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend((data.len() as u32).to_be_bytes());
    let begin = out.len();
    out.extend(kind);
    out.extend(data);
    out.extend(crc32fast::hash(&out[begin..]).to_be_bytes());
}
pub fn render() -> std::io::Result<Vec<u8>> {
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    chunk(
        &mut png,
        b"IHDR",
        b"\x00\x00\x01\xc2\x00\x00\x00\x86\x08\x06\0\0\0",
    );
    let mut raster = Vec::with_capacity(134 * 1801);
    for y in 0..134 {
        raster.push(0);
        for x in 0..450 {
            raster.extend(pixel(x, y));
        }
    }
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(&raster)?;
    chunk(&mut png, b"IDAT", &encoder.finish()?);
    chunk(&mut png, b"IEND", &[]);
    Ok(png)
}
