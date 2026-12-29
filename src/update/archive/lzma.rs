//! Pure-Rust LZMA1, LZMA2, and x86 BCJ decoders for 7z archives.
use anyhow::{Result, bail, ensure};
use std::io::{Read, Write};

const K_NUM_POS_BITS_MAX: usize = 4;
const K_NUM_STATES: usize = 12;
const K_NUM_LEN_TO_POS_STATES: usize = 4;
const K_NUM_ALIGN_BITS: usize = 4;
const K_START_POS_MODEL_INDEX: usize = 4;
const K_END_POS_MODEL_INDEX: usize = 14;
const K_NUM_FULL_DISTANCES: usize = 1 << (K_END_POS_MODEL_INDEX >> 1);
const K_MATCH_MIN_LEN: usize = 2;
const K_BIT_MODEL_TOTAL_BITS: u32 = 11;
const K_BIT_MODEL_TOTAL: u32 = 1 << K_BIT_MODEL_TOTAL_BITS;
const K_NUM_MOVE_BITS: u32 = 5;
const K_TOP_VALUE: u32 = 1 << 24;

#[derive(Clone, Copy)]
struct RangeDecoder {
    range: u32,
    code: u32,
}

impl RangeDecoder {
    fn new(reader: &mut impl Read) -> Result<Self> {
        let mut head = [0u8; 5];
        reader.read_exact(&mut head)?;
        ensure!(head[0] == 0, "LZMA 区间编码起始字节无效");
        let code = u32::from_be_bytes([head[1], head[2], head[3], head[4]]);
        Ok(Self {
            range: 0xFFFF_FFFF,
            code,
        })
    }

    #[inline]
    fn normalize(&mut self, reader: &mut impl Read) -> Result<()> {
        if self.range < K_TOP_VALUE {
            let mut b = [0u8; 1];
            reader.read_exact(&mut b)?;
            self.code = (self.code << 8) | (b[0] as u32);
            self.range <<= 8;
        }
        Ok(())
    }

    #[inline]
    fn decode_bit(&mut self, reader: &mut impl Read, prob: &mut u16) -> Result<u32> {
        let p = *prob as u32;
        let bound = (self.range >> K_BIT_MODEL_TOTAL_BITS) * p;
        let bit = if self.code < bound {
            self.range = bound;
            *prob = (p + ((K_BIT_MODEL_TOTAL - p) >> K_NUM_MOVE_BITS)) as u16;
            0
        } else {
            self.range -= bound;
            self.code -= bound;
            *prob = (p - (p >> K_NUM_MOVE_BITS)) as u16;
            1
        };
        self.normalize(reader)?;
        Ok(bit)
    }

    fn decode_direct_bits(&mut self, reader: &mut impl Read, mut num_bits: usize) -> Result<u32> {
        let mut res = 0u32;
        while num_bits > 0 {
            self.range >>= 1;
            self.code = self.code.wrapping_sub(self.range);
            let t = 0u32.wrapping_sub(self.code >> 31);
            self.code = self.code.wrapping_add(self.range & t);
            res = (res << 1) | (t.wrapping_add(1));
            self.normalize(reader)?;
            num_bits -= 1;
        }
        Ok(res)
    }

    fn decode_bit_tree(
        &mut self,
        reader: &mut impl Read,
        probs: &mut [u16],
        num_bits: usize,
    ) -> Result<u32> {
        let mut m = 1usize;
        for _ in 0..num_bits {
            m = (m << 1) | (self.decode_bit(reader, &mut probs[m])? as usize);
        }
        Ok((m - (1 << num_bits)) as u32)
    }

    fn decode_reverse_bit_tree(
        &mut self,
        reader: &mut impl Read,
        probs: &mut [u16],
        num_bits: usize,
    ) -> Result<u32> {
        let mut m = 1usize;
        let mut symbol = 0u32;
        for i in 0..num_bits {
            let bit = self.decode_bit(reader, &mut probs[m])?;
            m = (m << 1) | (bit as usize);
            symbol |= bit << i;
        }
        Ok(symbol)
    }
}

struct LenDecoder {
    choice: u16,
    choice2: u16,
    low: [[u16; 8]; 1 << K_NUM_POS_BITS_MAX],
    mid: [[u16; 8]; 1 << K_NUM_POS_BITS_MAX],
    high: [u16; 256],
}

impl LenDecoder {
    fn new() -> Self {
        Self {
            choice: 1024,
            choice2: 1024,
            low: [[1024; 8]; 1 << K_NUM_POS_BITS_MAX],
            mid: [[1024; 8]; 1 << K_NUM_POS_BITS_MAX],
            high: [1024; 256],
        }
    }

    fn reset(&mut self) {
        self.choice = 1024;
        self.choice2 = 1024;
        self.low = [[1024; 8]; 1 << K_NUM_POS_BITS_MAX];
        self.mid = [[1024; 8]; 1 << K_NUM_POS_BITS_MAX];
        self.high = [1024; 256];
    }

    fn decode(
        &mut self,
        rc: &mut RangeDecoder,
        reader: &mut impl Read,
        pos_state: usize,
    ) -> Result<usize> {
        if rc.decode_bit(reader, &mut self.choice)? == 0 {
            return Ok(rc.decode_bit_tree(reader, &mut self.low[pos_state], 3)? as usize);
        }
        if rc.decode_bit(reader, &mut self.choice2)? == 0 {
            return Ok(8 + rc.decode_bit_tree(reader, &mut self.mid[pos_state], 3)? as usize);
        }
        Ok(16 + rc.decode_bit_tree(reader, &mut self.high, 8)? as usize)
    }
}

struct Window {
    buf: Vec<u8>,
    pos: usize,
    full: bool,
    total_written: u64,
}

impl Window {
    fn new(dict_size: usize) -> Self {
        let cap = dict_size.max(4096);
        Self {
            buf: vec![0u8; cap],
            pos: 0,
            full: false,
            total_written: 0,
        }
    }

    fn reset(&mut self) {
        self.pos = 0;
        self.full = false;
    }

    fn put_byte(&mut self, b: u8, out: &mut impl Write) -> Result<()> {
        self.buf[self.pos] = b;
        self.pos += 1;
        if self.pos == self.buf.len() {
            self.pos = 0;
            self.full = true;
        }
        self.total_written += 1;
        out.write_all(&[b])?;
        Ok(())
    }

    fn get_byte(&self, dist: usize) -> Result<u8> {
        let available = if self.full { self.buf.len() } else { self.pos };
        ensure!(dist < available, "LZMA 字典回溯距离越界");
        let idx = if self.pos > dist {
            self.pos - dist - 1
        } else {
            self.buf.len() + self.pos - dist - 1
        };
        Ok(self.buf[idx])
    }

    fn copy_match(&mut self, dist: usize, len: usize, out: &mut impl Write) -> Result<()> {
        for _ in 0..len {
            let b = self.get_byte(dist)?;
            self.put_byte(b, out)?;
        }
        Ok(())
    }
}

struct LzmaState {
    lc: u32,
    lp: u32,
    pb: u32,
    state: usize,
    rep: [usize; 4],
    is_match: [[u16; 1 << K_NUM_POS_BITS_MAX]; K_NUM_STATES],
    is_rep: [u16; K_NUM_STATES],
    is_rep_g0: [u16; K_NUM_STATES],
    is_rep_g1: [u16; K_NUM_STATES],
    is_rep_g2: [u16; K_NUM_STATES],
    is_rep0_long: [[u16; 1 << K_NUM_POS_BITS_MAX]; K_NUM_STATES],
    pos_slot: [[u16; 64]; K_NUM_LEN_TO_POS_STATES],
    pos_decoders: [u16; 1 + K_NUM_FULL_DISTANCES - K_END_POS_MODEL_INDEX],
    align_probs: [u16; 1 << K_NUM_ALIGN_BITS],
    len_dec: LenDecoder,
    rep_len_dec: LenDecoder,
    lit_probs: Vec<[u16; 0x300]>,
}

impl LzmaState {
    fn new(lc: u32, lp: u32, pb: u32) -> Result<Self> {
        ensure!(lc <= 8 && lp <= 4 && pb <= 4 && lc + lp <= 8, "LZMA 参数超出规范范围");
        let mut s = Self {
            lc,
            lp,
            pb,
            state: 0,
            rep: [0; 4],
            is_match: [[1024; 1 << K_NUM_POS_BITS_MAX]; K_NUM_STATES],
            is_rep: [1024; K_NUM_STATES],
            is_rep_g0: [1024; K_NUM_STATES],
            is_rep_g1: [1024; K_NUM_STATES],
            is_rep_g2: [1024; K_NUM_STATES],
            is_rep0_long: [[1024; 1 << K_NUM_POS_BITS_MAX]; K_NUM_STATES],
            pos_slot: [[1024; 64]; K_NUM_LEN_TO_POS_STATES],
            pos_decoders: [1024; 1 + K_NUM_FULL_DISTANCES - K_END_POS_MODEL_INDEX],
            align_probs: [1024; 1 << K_NUM_ALIGN_BITS],
            len_dec: LenDecoder::new(),
            rep_len_dec: LenDecoder::new(),
            lit_probs: vec![[1024; 0x300]; 1 << (lc + lp)],
        };
        s.reset_probs();
        Ok(s)
    }

    fn set_props(&mut self, prop_byte: u8) -> Result<()> {
        ensure!(prop_byte < 9 * 5 * 5, "LZMA 属性字节无效");
        let lc = (prop_byte % 9) as u32;
        let rem = prop_byte / 9;
        let lp = (rem % 5) as u32;
        let pb = (rem / 5) as u32;
        ensure!(lc + lp <= 8, "LZMA lc+lp 超出范围");
        self.lc = lc;
        self.lp = lp;
        self.pb = pb;
        self.lit_probs = vec![[1024; 0x300]; 1 << (lc + lp)];
        self.reset_probs();
        Ok(())
    }

    fn reset_probs(&mut self) {
        self.state = 0;
        self.rep = [0; 4];
        self.is_match = [[1024; 1 << K_NUM_POS_BITS_MAX]; K_NUM_STATES];
        self.is_rep = [1024; K_NUM_STATES];
        self.is_rep_g0 = [1024; K_NUM_STATES];
        self.is_rep_g1 = [1024; K_NUM_STATES];
        self.is_rep_g2 = [1024; K_NUM_STATES];
        self.is_rep0_long = [[1024; 1 << K_NUM_POS_BITS_MAX]; K_NUM_STATES];
        self.pos_slot = [[1024; 64]; K_NUM_LEN_TO_POS_STATES];
        self.pos_decoders = [1024; 1 + K_NUM_FULL_DISTANCES - K_END_POS_MODEL_INDEX];
        self.align_probs = [1024; 1 << K_NUM_ALIGN_BITS];
        self.len_dec.reset();
        self.rep_len_dec.reset();
        for p in &mut self.lit_probs {
            *p = [1024; 0x300];
        }
    }

    fn decode_chunk(
        &mut self,
        rc: &mut RangeDecoder,
        reader: &mut impl Read,
        window: &mut Window,
        out: &mut impl Write,
        unpacked_len: u64,
    ) -> Result<()> {
        let target = window.total_written + unpacked_len;
        let pb_mask = (1usize << self.pb) - 1;
        let lp_mask = (1usize << self.lp) - 1;
        while window.total_written < target {
            let pos_state = (window.total_written as usize) & pb_mask;
            if rc.decode_bit(reader, &mut self.is_match[self.state][pos_state])? == 0 {
                let prev_byte = if window.total_written == 0 {
                    0
                } else {
                    window.get_byte(0)?
                };
                let lit_state = (((window.total_written as usize) & lp_mask) << self.lc)
                    | ((prev_byte as usize) >> (8 - self.lc));
                let probs = &mut self.lit_probs[lit_state];
                let mut symbol = 1usize;
                if self.state >= 7 {
                    let mut match_byte = window.get_byte(self.rep[0])? as usize;
                    while symbol < 0x100 {
                        let match_bit = (match_byte >> 7) & 1;
                        match_byte <<= 1;
                        let bit = rc.decode_bit(
                            reader,
                            &mut probs[((1 + match_bit) << 8) + symbol],
                        )? as usize;
                        symbol = (symbol << 1) | bit;
                        if match_bit != bit {
                            break;
                        }
                    }
                }
                while symbol < 0x100 {
                    let bit = rc.decode_bit(reader, &mut probs[symbol])? as usize;
                    symbol = (symbol << 1) | bit;
                }
                window.put_byte(symbol as u8, out)?;
                self.state = if self.state < 4 {
                    0
                } else if self.state < 10 {
                    self.state - 3
                } else {
                    self.state - 6
                };
            } else {
                let len;
                if rc.decode_bit(reader, &mut self.is_rep[self.state])? == 1 {
                    if rc.decode_bit(reader, &mut self.is_rep_g0[self.state])? == 0 {
                        if rc.decode_bit(reader, &mut self.is_rep0_long[self.state][pos_state])?
                            == 0
                        {
                            self.state = if self.state < 7 { 9 } else { 11 };
                            let b = window.get_byte(self.rep[0])?;
                            window.put_byte(b, out)?;
                            continue;
                        }
                    } else {
                        let dist = if rc.decode_bit(reader, &mut self.is_rep_g1[self.state])? == 0 {
                            self.rep[1]
                        } else {
                            let d = if rc.decode_bit(reader, &mut self.is_rep_g2[self.state])? == 0
                            {
                                self.rep[2]
                            } else {
                                let d3 = self.rep[3];
                                self.rep[3] = self.rep[2];
                                d3
                            };
                            self.rep[2] = self.rep[1];
                            d
                        };
                        self.rep[1] = self.rep[0];
                        self.rep[0] = dist;
                    }
                    len = self.rep_len_dec.decode(rc, reader, pos_state)? + K_MATCH_MIN_LEN;
                    self.state = if self.state < 7 { 8 } else { 11 };
                } else {
                    self.rep[3] = self.rep[2];
                    self.rep[2] = self.rep[1];
                    self.rep[1] = self.rep[0];
                    len = self.len_dec.decode(rc, reader, pos_state)? + K_MATCH_MIN_LEN;
                    self.state = if self.state < 7 { 7 } else { 10 };
                    let len_state = (len - K_MATCH_MIN_LEN).min(K_NUM_LEN_TO_POS_STATES - 1);
                    let pos_slot =
                        rc.decode_bit_tree(reader, &mut self.pos_slot[len_state], 6)? as usize;
                    if pos_slot >= K_START_POS_MODEL_INDEX {
                        let num_direct_bits = (pos_slot >> 1) - 1;
                        let mut dist = (2 | (pos_slot & 1)) << num_direct_bits;
                        if pos_slot < K_END_POS_MODEL_INDEX {
                            let base = dist - pos_slot;
                            dist += rc.decode_reverse_bit_tree(
                                reader,
                                &mut self.pos_decoders[base..],
                                num_direct_bits,
                            )? as usize;
                        } else {
                            dist += (rc.decode_direct_bits(
                                reader,
                                num_direct_bits - K_NUM_ALIGN_BITS,
                            )? as usize)
                                << K_NUM_ALIGN_BITS;
                            dist += rc.decode_reverse_bit_tree(
                                reader,
                                &mut self.align_probs,
                                K_NUM_ALIGN_BITS,
                            )? as usize;
                        }
                        self.rep[0] = dist;
                    } else {
                        self.rep[0] = pos_slot;
                    }
                    if self.rep[0] == 0xFFFF_FFFF {
                        break;
                    }
                }
                let remaining = (target - window.total_written) as usize;
                ensure!(len <= remaining, "LZMA 匹配长度超出声明解压长度");
                window.copy_match(self.rep[0], len, out)?;
            }
        }
        Ok(())
    }
}

/// Decodes a raw LZMA1 stream with 5-byte properties header (`prop_byte` + `dict_size: u32 LE`).
pub fn decode_lzma1(
    props: &[u8],
    reader: &mut impl Read,
    out: &mut impl Write,
    unpacked_size: u64,
) -> Result<()> {
    ensure!(props.len() == 5, "LZMA1 属性长度必须为 5 字节");
    let dict_size = u32::from_le_bytes(props[1..5].try_into()?) as usize;
    ensure!(dict_size <= 256 * 1024 * 1024, "LZMA 字典超过安全上限");
    let mut state = LzmaState::new(0, 0, 0)?;
    state.set_props(props[0])?;
    let mut window = Window::new(dict_size);
    let mut rc = RangeDecoder::new(reader)?;
    state.decode_chunk(&mut rc, reader, &mut window, out, unpacked_size)?;
    ensure!(
        window.total_written == unpacked_size,
        "LZMA1 解压长度不符"
    );
    Ok(())
}

/// Decodes an LZMA2 stream with 1-byte dictionary property.
pub fn decode_lzma2(
    props: &[u8],
    reader: &mut impl Read,
    out: &mut impl Write,
    unpacked_size: u64,
) -> Result<()> {
    ensure!(props.len() == 1, "LZMA2 属性长度必须为 1 字节");
    let p = props[0];
    ensure!(p <= 40, "LZMA2 字典属性无效");
    let dict_size: usize = if p == 40 {
        // Cap to safe memory bound; 4 GiB dict is not used in game archives.
        bail!("LZMA2 4 GiB 字典超出内存安全限制");
    } else {
        ((2 | ((p as usize) & 1)) << ((p as usize) / 2 + 11)).min(256 * 1024 * 1024)
    };

    let mut window = Window::new(dict_size);
    let mut state = LzmaState::new(0, 0, 0)?;
    let mut has_props = false;
    let mut need_dict_reset = true;

    loop {
        let mut ctrl_b = [0u8; 1];
        reader.read_exact(&mut ctrl_b)?;
        let ctrl = ctrl_b[0];
        if ctrl == 0x00 {
            break;
        }
        if ctrl < 0x80 {
            match ctrl {
                0x01 => {
                    window.reset();
                    need_dict_reset = false;
                }
                0x02 => {
                    ensure!(!need_dict_reset, "LZMA2 缺少初始字典重置");
                }
                _ => bail!("LZMA2 控制字节无效：0x{ctrl:02x}"),
            }
            let mut len_b = [0u8; 2];
            reader.read_exact(&mut len_b)?;
            let chunk_len = u16::from_be_bytes(len_b) as usize + 1;
            let mut raw = vec![0u8; chunk_len];
            reader.read_exact(&mut raw)?;
            for b in raw {
                window.put_byte(b, out)?;
            }
        } else {
            let reset_mode = (ctrl >> 5) & 0x03;
            if reset_mode == 3 {
                window.reset();
                need_dict_reset = false;
            } else {
                ensure!(!need_dict_reset, "LZMA2 缺少初始字典重置");
            }
            let mut hdr = [0u8; 4];
            reader.read_exact(&mut hdr)?;
            let unpack_chunk =
                (((ctrl as usize & 0x1f) << 16) | (u16::from_be_bytes([hdr[0], hdr[1]]) as usize))
                    + 1;
            let pack_chunk = u16::from_be_bytes([hdr[2], hdr[3]]) as usize + 1;

            if reset_mode >= 2 {
                let mut prop_b = [0u8; 1];
                reader.read_exact(&mut prop_b)?;
                state.set_props(prop_b[0])?;
                has_props = true;
            } else if reset_mode == 1 {
                ensure!(has_props, "LZMA2 缺少属性初始化");
                state.reset_probs();
            } else {
                ensure!(has_props, "LZMA2 缺少属性初始化");
            }

            let mut packed = vec![0u8; pack_chunk];
            reader.read_exact(&mut packed)?;
            let mut cursor = std::io::Cursor::new(&packed);
            let mut rc = RangeDecoder::new(&mut cursor)?;
            state.decode_chunk(&mut rc, &mut cursor, &mut window, out, unpack_chunk as u64)?;
        }
        ensure!(
            window.total_written <= unpacked_size,
            "LZMA2 解压数据超过声明大小"
        );
    }

    ensure!(
        window.total_written == unpacked_size,
        "LZMA2 解压长度与声明不符"
    );
    Ok(())
}

/// Applies inverse x86 BCJ filter (7z codec `03 03 01 03`) in-place.
pub fn bcj_x86_decode(data: &mut [u8]) {
    if data.len() < 5 {
        return;
    }
    const MASK_TO_ALLOWED: [bool; 8] = [true, true, true, false, true, false, false, false];
    const MASK_TO_BIT: [u8; 8] = [0, 1, 2, 2, 3, 3, 3, 3];
    let mut prev_mask: u32 = 0;
    let mut prev_pos: isize = -5;
    let mut pos: usize = 0;
    let limit = data.len() - 4;
    while pos < limit {
        if (data[pos] & 0xFE) != 0xE8 {
            pos += 1;
            continue;
        }
        let d = (pos as isize) - prev_pos;
        if d > 3 {
            prev_mask = 0;
        } else {
            prev_mask = (prev_mask << (d - 1)) & 7;
            if prev_mask != 0 {
                let idx = MASK_TO_BIT[prev_mask as usize] as usize;
                let b = data[pos + 4 - idx];
                if !MASK_TO_ALLOWED[prev_mask as usize] || matches!(b, 0x00 | 0xFF) {
                    prev_pos = pos as isize;
                    prev_mask = ((prev_mask << 1) & 7) | 1;
                    pos += 1;
                    continue;
                }
            }
        }
        prev_pos = pos as isize;
        let b4 = data[pos + 4];
        if matches!(b4, 0x00 | 0xFF) {
            let mut src = u32::from_le_bytes([
                data[pos + 1],
                data[pos + 2],
                data[pos + 3],
                data[pos + 4],
            ]);
            let mut dest;
            loop {
                dest = src.wrapping_sub((pos as u32).wrapping_add(5));
                if prev_mask == 0 {
                    break;
                }
                let index = MASK_TO_BIT[prev_mask as usize] as usize;
                let b = (dest >> (24 - index * 8)) as u8;
                if !matches!(b, 0x00 | 0xFF) {
                    break;
                }
                src = dest ^ ((1u32 << (32 - index * 8)).wrapping_sub(1));
            }
            data[pos + 1] = dest as u8;
            data[pos + 2] = (dest >> 8) as u8;
            data[pos + 3] = (dest >> 16) as u8;
            data[pos + 4] = !(((dest >> 24) & 1).wrapping_sub(1)) as u8;
            pos += 5;
            prev_mask = 0;
        } else {
            prev_mask = ((prev_mask << 1) & 7) | 1;
            pos += 1;
        }
    }
}
