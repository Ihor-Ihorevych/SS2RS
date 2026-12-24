//! The bit-packed member bodies of create and update messages (spec section 5).
//!
//! A body is a little-endian bit stream (bit 0 of byte 0 first). Its **first three bits** hold the
//! number of bits used in the last byte (1 to 7, and 0 for all eight); reading starts at bit 3. The rest is a list of
//! `(member index: 8 bits, value)` pairs until the end mark. The value's encoding depends on the
//! member's [`Kind`] in the class's network descriptor, which the stream does not carry: a reader
//! must know the class's member table ([`crate::puppet`] has the prefix shared by all puppets).
//! The pairs come in increasing member order.

/// How a member is packed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A float as a signed variable-length integer of 1/256 units.
    Float,
    /// One bit.
    Bool,
    /// Eight bits.
    U8,
    /// One flag bit, then 8 bits (flag 0) or 16 bits (flag 1).
    U16,
    /// A variable-length unsigned integer: 2 size bits (0: 8 bits, 1: 16 bits, 2: 24 bits as
    /// 8 high + 16 low, 3: 32 bits). Also used for enumerations, string table indices (names and
    /// resource paths) and pointer-sized values.
    U32,
    /// A string: a [`Kind::U16`] length, then that many bytes from the next byte boundary.
    String,
    /// An entity handle: 8 high bits, then a [`Kind::U32`] for the low 24 bits.
    Handle,
}

/// A decoded member value.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    /// [`Kind::Float`], already divided by 256.
    Float(f32),
    /// [`Kind::Bool`].
    Bool(bool),
    /// [`Kind::U8`], [`Kind::U16`] or [`Kind::U32`].
    Int(u32),
    /// [`Kind::String`].
    Str(Vec<u8>),
    /// [`Kind::Handle`].
    Handle(u32),
}

impl Value {
    /// The value as a float when it is one.
    pub fn as_f32(&self) -> Option<f32> {
        match self {
            Value::Float(f) => Some(*f),
            _ => None,
        }
    }
    /// The value as an integer (ints, bools and handles).
    pub fn as_u32(&self) -> Option<u32> {
        match self {
            Value::Int(v) | Value::Handle(v) => Some(*v),
            Value::Bool(b) => Some(u32::from(*b)),
            _ => None,
        }
    }
}

/// A reader over a body.
#[derive(Clone, Debug)]
pub struct BitReader<'a> {
    data: &'a [u8],
    pos: usize,
    end: usize,
}

/// The stream ran past its end mark.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Overrun;

impl<'a> BitReader<'a> {
    /// A reader positioned after the three end-mark bits. An empty body has no members.
    pub fn new(data: &'a [u8]) -> Self {
        let end = match data.first() {
            None => 0,
            Some(b0) => (data.len() - 1) * 8 + usize::from((b0 & 7).wrapping_sub(1) & 7) + 1,
        };
        BitReader { data, pos: 3, end }
    }

    /// Bit position from the start of the body.
    pub fn position(&self) -> usize {
        self.pos
    }

    /// Bit position of the end mark.
    pub fn end(&self) -> usize {
        self.end
    }

    /// True once the end mark is reached (the original stops reading members here).
    pub fn at_end(&self) -> bool {
        self.pos >= self.end
    }

    /// Reads `n` (at most 32) bits, least significant first.
    pub fn bits(&mut self, n: u32) -> Result<u32, Overrun> {
        let mut v = 0u32;
        for i in 0..n {
            let byte = self.data.get(self.pos / 8).ok_or(Overrun)?;
            v |= u32::from((byte >> (self.pos % 8)) & 1) << i;
            self.pos += 1;
        }
        Ok(v)
    }

    /// [`Kind::U16`].
    pub fn uword(&mut self) -> Result<u32, Overrun> {
        if self.bits(1)? == 0 {
            self.bits(8)
        } else {
            self.bits(16)
        }
    }

    /// [`Kind::U32`].
    pub fn ulong(&mut self) -> Result<u32, Overrun> {
        Ok(match self.bits(2)? {
            0 => self.bits(8)?,
            1 => self.bits(16)?,
            2 => {
                let hi = self.bits(8)?;
                (hi << 16) | self.bits(16)?
            }
            _ => self.bits(32)?,
        })
    }

    /// A sign bit, then [`BitReader::ulong`] of the magnitude.
    pub fn slong(&mut self) -> Result<i64, Overrun> {
        let negative = self.bits(1)? == 1;
        let m = i64::from(self.ulong()?);
        Ok(if negative { -m } else { m })
    }

    /// Reads one value of `kind`.
    pub fn value(&mut self, kind: Kind) -> Result<Value, Overrun> {
        Ok(match kind {
            Kind::Float => Value::Float((self.slong()? as f64 / 256.0) as f32),
            Kind::Bool => Value::Bool(self.bits(1)? == 1),
            Kind::U8 => Value::Int(self.bits(8)?),
            Kind::U16 => Value::Int(self.uword()?),
            Kind::U32 => Value::Int(self.ulong()?),
            Kind::Handle => {
                let hi = self.bits(8)?;
                Value::Handle((hi << 24) | (self.ulong()? & 0x00ff_ffff))
            }
            Kind::String => {
                let n = self.uword()? as usize;
                let start = self.pos.div_ceil(8);
                let bytes = self.data.get(start..start + n).ok_or(Overrun)?;
                self.pos = (start + n) * 8;
                Value::Str(bytes.to_vec())
            }
        })
    }
}

/// The result of [`decode_members`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Members {
    /// The members read, `(index, value)`, in stream order.
    pub values: Vec<(u8, Value)>,
    /// `true` when the body was read to its end mark exactly; `false` when reading stopped at a
    /// member outside `kinds`, at an index not above the previous one, or at an overrun (the
    /// members before that point are still valid).
    pub complete: bool,
}

impl Members {
    /// The value of member `index`, if it was in the body.
    pub fn get(&self, index: u8) -> Option<&Value> {
        self.values
            .iter()
            .find(|(i, _)| *i == index)
            .map(|(_, v)| v)
    }
}

/// Reads the members of `body` with the member table `kinds` (index = position in the table).
pub fn decode_members(body: &[u8], kinds: &[Kind]) -> Members {
    let mut r = BitReader::new(body);
    let mut out = Members::default();
    let mut last: Option<u8> = None;
    while !r.at_end() {
        let Ok(index) = r.bits(8) else { return out };
        let index = index as u8;
        if last.is_some_and(|l| index <= l) {
            return out;
        }
        let Some(&kind) = kinds.get(usize::from(index)) else {
            return out;
        };
        match r.value(kind) {
            Ok(v) if r.position() <= r.end() => out.values.push((index, v)),
            _ => return out,
        }
        last = Some(index);
    }
    out.complete = body.is_empty() || r.position() == r.end();
    out
}
