//! How each block state is drawn, from blockinfo.bin (tools/pack_blockinfo.py).

#[derive(Clone, Copy, Default)]
pub struct Info {
    /// 0 invisible, 1 solid, 2 water
    pub class: u8,
    pub top: u16,
    pub side: u16,
}

pub const INVISIBLE: u8 = 0;
pub const WATER: u8 = 2;

pub struct BlockInfo {
    pub states: Vec<Info>,
}

impl BlockInfo {
    pub fn parse(bytes: &[u8]) -> Result<BlockInfo, String> {
        if bytes.len() < 8 || &bytes[..4] != b"HZBI" {
            return Err("blockinfo: bad header".into());
        }
        let count = u32::from_le_bytes(bytes[4..8].try_into().unwrap()) as usize;
        let body = &bytes[8..];
        if body.len() != count * 5 {
            return Err("blockinfo: wrong size".into());
        }
        let states = body
            .chunks_exact(5)
            .map(|r| Info {
                class: r[0],
                top: u16::from_le_bytes([r[1], r[2]]),
                side: u16::from_le_bytes([r[3], r[4]]),
            })
            .collect();
        Ok(BlockInfo { states })
    }
    #[inline]
    pub fn get(&self, state: u16) -> Info {
        self.states.get(state as usize).copied().unwrap_or_default()
    }
}
