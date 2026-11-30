pub fn ash_crc16(data: &[u8]) -> u16 {
    let mut crc: u16 = 0xFFFF;
    for &b in data {
        crc ^= (b as u16) << 8;
        for _ in 0..8 {
            crc = if (crc & 0x8000) != 0 {
                (crc << 1) ^ 0x1021
            } else {
                crc << 1
            };
        }
    }
    crc
}

pub fn ash_randomize(data: &mut [u8]) {
    let mut rand: u8 = 0x42;
    for b in data.iter_mut() {
        *b ^= rand;
        rand = if (rand & 0x01) == 0 {
            rand >> 1
        } else {
            (rand >> 1) ^ 0xB8
        };
    }
}

pub fn stuff_and_frame(raw: &[u8]) -> Vec<u8> {
    let crc = ash_crc16(raw);
    let mut with_crc = Vec::with_capacity(raw.len() + 2);
    with_crc.extend_from_slice(raw);
    with_crc.push((crc >> 8) as u8);
    with_crc.push((crc & 0xFF) as u8);

    let mut out = Vec::with_capacity(with_crc.len() + 4);
    for b in with_crc {
        match b {
            0x7E | 0x7D | 0x11 | 0x13 | 0x18 | 0x1A => {
                out.push(0x7D);
                out.push(b ^ 0x20);
            }
            _ => out.push(b),
        }
    }
    out.push(0x7E);
    out
}

pub fn decode_ash_frame(raw_frame: &[u8]) -> Option<(u8, Vec<u8>)> {
    let mut unescaped = Vec::with_capacity(raw_frame.len());
    let mut esc = false;
    for &b in raw_frame {
        if b == 0x1A {
            return None;
        }
        if b == 0x7E {
            break;
        }
        if esc {
            unescaped.push(b ^ 0x20);
            esc = false;
        } else if b == 0x7D {
            esc = true;
        } else {
            unescaped.push(b);
        }
    }
    if unescaped.len() < 3 {
        return None;
    }
    let rx_crc = ((unescaped.get(unescaped.len() - 2).copied()? as u16) << 8)
        | (unescaped.last().copied()? as u16);
    let calc = ash_crc16(&unescaped[..unescaped.len() - 2]);
    if rx_crc != calc {
        return None;
    }
    let ctrl = *unescaped.first()?;
    let mut payload = unescaped.get(1..unescaped.len() - 2)?.to_vec();
    if (ctrl & 0x80) == 0 {
        ash_randomize(&mut payload);
    }
    Some((ctrl, payload))
}
