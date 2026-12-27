//! Non-generic MessagePack codec wire-compatible with `rmp_serde`'s named
//! encoding (`write_named` / `from_slice`).
//!
//! Unlike `rmp_serde::Serializer<W, C>` and `rmp_serde::Deserializer<R, C>`
//! (which are generic over reader/writer/config and therefore re-monomorphize
//! the entire encoder and decoder in every downstream crate and CGU), every
//! wire-format read and write primitive here is a concrete non-generic function
//! compiled once inside `swlsp-indexer`.

use std::fmt;

use rmp::Marker;
use serde::de::{
    self, DeserializeOwned, DeserializeSeed, EnumAccess, MapAccess, SeqAccess, VariantAccess,
    Visitor,
};
use serde::ser::{
    self, Serialize, SerializeMap, SerializeSeq, SerializeStruct, SerializeStructVariant,
    SerializeTuple, SerializeTupleStruct, SerializeTupleVariant,
};

#[derive(Debug, Clone)]
pub(crate) struct CodecError(pub(crate) String);

impl CodecError {
    #[inline(never)]
    fn msg(message: impl Into<String>) -> Self {
        Self(message.into())
    }

    #[inline(never)]
    fn unexpected_eof() -> Self {
        Self("unexpected end of MessagePack input".to_owned())
    }

    #[inline(never)]
    fn unexpected_marker(expected: &str, marker: Marker) -> Self {
        Self(format!("expected {expected}, found {marker:?}"))
    }
}

impl fmt::Display for CodecError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for CodecError {}

impl ser::Error for CodecError {
    #[inline(never)]
    fn custom<T: fmt::Display>(msg: T) -> Self {
        Self(msg.to_string())
    }
}

impl de::Error for CodecError {
    #[inline(never)]
    fn custom<T: fmt::Display>(msg: T) -> Self {
        Self(msg.to_string())
    }
}

type Result<T> = std::result::Result<T, CodecError>;

pub(crate) fn write_named<T: Serialize + ?Sized>(buffer: &mut Vec<u8>, value: &T) -> Result<()> {
    let mut encoder = Encoder { buf: buffer };
    value.serialize(&mut encoder)
}

pub(crate) fn from_slice<T: DeserializeOwned>(input: &[u8]) -> Result<T> {
    let mut decoder = Decoder { input };
    T::deserialize(&mut decoder)
}

// ---------------------------------------------------------------------------
// Encoder (non-generic wire primitives compiled once in this crate)
// ---------------------------------------------------------------------------

struct Encoder<'a> {
    buf: &'a mut Vec<u8>,
}

impl Encoder<'_> {
    #[inline(never)]
    fn w_bool(&mut self, v: bool) -> Result<()> {
        rmp::encode::write_bool(self.buf, v).map_err(|e| CodecError::msg(e.to_string()))
    }

    #[inline(never)]
    fn w_sint(&mut self, v: i64) -> Result<()> {
        rmp::encode::write_sint(self.buf, v)
            .map(|_| ())
            .map_err(|e| CodecError::msg(e.to_string()))
    }

    #[inline(never)]
    fn w_uint(&mut self, v: u64) -> Result<()> {
        rmp::encode::write_uint(self.buf, v)
            .map(|_| ())
            .map_err(|e| CodecError::msg(e.to_string()))
    }

    #[inline(never)]
    fn w_f32(&mut self, v: f32) -> Result<()> {
        rmp::encode::write_f32(self.buf, v).map_err(|e| CodecError::msg(e.to_string()))
    }

    #[inline(never)]
    fn w_f64(&mut self, v: f64) -> Result<()> {
        rmp::encode::write_f64(self.buf, v).map_err(|e| CodecError::msg(e.to_string()))
    }

    #[inline(never)]
    fn w_str(&mut self, v: &str) -> Result<()> {
        rmp::encode::write_str(self.buf, v).map_err(|e| CodecError::msg(e.to_string()))
    }

    #[inline(never)]
    fn w_bin(&mut self, v: &[u8]) -> Result<()> {
        rmp::encode::write_bin(self.buf, v).map_err(|e| CodecError::msg(e.to_string()))
    }

    #[inline(never)]
    fn w_nil(&mut self) -> Result<()> {
        rmp::encode::write_nil(self.buf).map_err(|e| CodecError::msg(e.to_string()))
    }

    #[inline(never)]
    fn w_array_len(&mut self, len: usize) -> Result<()> {
        let len = u32::try_from(len).map_err(|_| CodecError::msg("array length exceeds u32"))?;
        rmp::encode::write_array_len(self.buf, len)
            .map(|_| ())
            .map_err(|e| CodecError::msg(e.to_string()))
    }

    #[inline(never)]
    fn w_map_len(&mut self, len: usize) -> Result<()> {
        let len = u32::try_from(len).map_err(|_| CodecError::msg("map length exceeds u32"))?;
        rmp::encode::write_map_len(self.buf, len)
            .map(|_| ())
            .map_err(|e| CodecError::msg(e.to_string()))
    }

    #[inline(never)]
    fn w_char(&mut self, v: char) -> Result<()> {
        let mut tmp = [0u8; 4];
        self.w_str(v.encode_utf8(&mut tmp))
    }

    #[inline(never)]
    fn w_i128(&mut self, v: i128) -> Result<()> {
        self.w_bin(&v.to_be_bytes())
    }

    #[inline(never)]
    fn w_u128(&mut self, v: u128) -> Result<()> {
        self.w_bin(&v.to_be_bytes())
    }
}

enum SeqEncoder<'a, 'b> {
    Direct(&'a mut Encoder<'b>),
    Buffered {
        target: &'a mut Vec<u8>,
        items: Vec<u8>,
        count: usize,
    },
}

enum MapEncoder<'a, 'b> {
    Direct(&'a mut Encoder<'b>),
    Buffered {
        target: &'a mut Vec<u8>,
        entries: Vec<u8>,
        count: usize,
    },
}

struct StructEncoder<'a, 'b> {
    enc: &'a mut Encoder<'b>,
}

impl<'a, 'b> ser::Serializer for &'a mut Encoder<'b> {
    type Ok = ();
    type Error = CodecError;
    type SerializeSeq = SeqEncoder<'a, 'b>;
    type SerializeTuple = StructEncoder<'a, 'b>;
    type SerializeTupleStruct = StructEncoder<'a, 'b>;
    type SerializeTupleVariant = StructEncoder<'a, 'b>;
    type SerializeMap = MapEncoder<'a, 'b>;
    type SerializeStruct = StructEncoder<'a, 'b>;
    type SerializeStructVariant = StructEncoder<'a, 'b>;

    fn serialize_bool(self, v: bool) -> Result<()> {
        self.w_bool(v)
    }

    fn serialize_i8(self, v: i8) -> Result<()> {
        self.w_sint(i64::from(v))
    }

    fn serialize_i16(self, v: i16) -> Result<()> {
        self.w_sint(i64::from(v))
    }

    fn serialize_i32(self, v: i32) -> Result<()> {
        self.w_sint(i64::from(v))
    }

    fn serialize_i64(self, v: i64) -> Result<()> {
        self.w_sint(v)
    }

    fn serialize_i128(self, v: i128) -> Result<()> {
        self.w_i128(v)
    }

    fn serialize_u8(self, v: u8) -> Result<()> {
        self.w_uint(u64::from(v))
    }

    fn serialize_u16(self, v: u16) -> Result<()> {
        self.w_uint(u64::from(v))
    }

    fn serialize_u32(self, v: u32) -> Result<()> {
        self.w_uint(u64::from(v))
    }

    fn serialize_u64(self, v: u64) -> Result<()> {
        self.w_uint(v)
    }

    fn serialize_u128(self, v: u128) -> Result<()> {
        self.w_u128(v)
    }

    fn serialize_f32(self, v: f32) -> Result<()> {
        self.w_f32(v)
    }

    fn serialize_f64(self, v: f64) -> Result<()> {
        self.w_f64(v)
    }

    fn serialize_char(self, v: char) -> Result<()> {
        self.w_char(v)
    }

    fn serialize_str(self, v: &str) -> Result<()> {
        self.w_str(v)
    }

    fn serialize_bytes(self, v: &[u8]) -> Result<()> {
        self.w_bin(v)
    }

    fn serialize_none(self) -> Result<()> {
        self.w_nil()
    }

    fn serialize_some<T: Serialize + ?Sized>(self, value: &T) -> Result<()> {
        value.serialize(self)
    }

    fn serialize_unit(self) -> Result<()> {
        self.w_nil()
    }

    fn serialize_unit_struct(self, _name: &'static str) -> Result<()> {
        self.w_array_len(0)
    }

    fn serialize_unit_variant(
        self,
        _name: &'static str,
        _variant_index: u32,
        variant: &'static str,
    ) -> Result<()> {
        self.w_str(variant)
    }

    fn serialize_newtype_struct<T: Serialize + ?Sized>(
        self,
        _name: &'static str,
        value: &T,
    ) -> Result<()> {
        value.serialize(self)
    }

    fn serialize_newtype_variant<T: Serialize + ?Sized>(
        self,
        _name: &'static str,
        _variant_index: u32,
        variant: &'static str,
        value: &T,
    ) -> Result<()> {
        self.w_map_len(1)?;
        self.w_str(variant)?;
        value.serialize(self)
    }

    fn serialize_seq(self, len: Option<usize>) -> Result<Self::SerializeSeq> {
        match len {
            Some(len) => {
                self.w_array_len(len)?;
                Ok(SeqEncoder::Direct(self))
            }
            None => Ok(SeqEncoder::Buffered {
                target: self.buf,
                items: Vec::new(),
                count: 0,
            }),
        }
    }

    fn serialize_tuple(self, len: usize) -> Result<Self::SerializeTuple> {
        self.w_array_len(len)?;
        Ok(StructEncoder { enc: self })
    }

    fn serialize_tuple_struct(
        self,
        _name: &'static str,
        len: usize,
    ) -> Result<Self::SerializeTupleStruct> {
        self.w_array_len(len)?;
        Ok(StructEncoder { enc: self })
    }

    fn serialize_tuple_variant(
        self,
        _name: &'static str,
        _variant_index: u32,
        variant: &'static str,
        len: usize,
    ) -> Result<Self::SerializeTupleVariant> {
        self.w_map_len(1)?;
        self.w_str(variant)?;
        self.w_array_len(len)?;
        Ok(StructEncoder { enc: self })
    }

    fn serialize_map(self, len: Option<usize>) -> Result<Self::SerializeMap> {
        match len {
            Some(len) => {
                self.w_map_len(len)?;
                Ok(MapEncoder::Direct(self))
            }
            None => Ok(MapEncoder::Buffered {
                target: self.buf,
                entries: Vec::new(),
                count: 0,
            }),
        }
    }

    fn serialize_struct(self, _name: &'static str, len: usize) -> Result<Self::SerializeStruct> {
        self.w_map_len(len)?;
        Ok(StructEncoder { enc: self })
    }

    fn serialize_struct_variant(
        self,
        _name: &'static str,
        _variant_index: u32,
        variant: &'static str,
        len: usize,
    ) -> Result<Self::SerializeStructVariant> {
        self.w_map_len(1)?;
        self.w_str(variant)?;
        self.w_map_len(len)?;
        Ok(StructEncoder { enc: self })
    }
}

impl SerializeSeq for SeqEncoder<'_, '_> {
    type Ok = ();
    type Error = CodecError;

    fn serialize_element<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<()> {
        match self {
            SeqEncoder::Direct(enc) => value.serialize(&mut **enc),
            SeqEncoder::Buffered { items, count, .. } => {
                *count += 1;
                let mut enc = Encoder { buf: items };
                value.serialize(&mut enc)
            }
        }
    }

    fn end(self) -> Result<()> {
        if let SeqEncoder::Buffered {
            target,
            items,
            count,
        } = self
        {
            let mut enc = Encoder { buf: target };
            enc.w_array_len(count)?;
            target.extend_from_slice(&items);
        }
        Ok(())
    }
}

impl SerializeMap for MapEncoder<'_, '_> {
    type Ok = ();
    type Error = CodecError;

    fn serialize_key<T: Serialize + ?Sized>(&mut self, key: &T) -> Result<()> {
        match self {
            MapEncoder::Direct(enc) => key.serialize(&mut **enc),
            MapEncoder::Buffered { entries, count, .. } => {
                *count += 1;
                let mut enc = Encoder { buf: entries };
                key.serialize(&mut enc)
            }
        }
    }

    fn serialize_value<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<()> {
        match self {
            MapEncoder::Direct(enc) => value.serialize(&mut **enc),
            MapEncoder::Buffered { entries, .. } => {
                let mut enc = Encoder { buf: entries };
                value.serialize(&mut enc)
            }
        }
    }

    fn end(self) -> Result<()> {
        if let MapEncoder::Buffered {
            target,
            entries,
            count,
        } = self
        {
            let mut enc = Encoder { buf: target };
            enc.w_map_len(count)?;
            target.extend_from_slice(&entries);
        }
        Ok(())
    }
}

impl SerializeTuple for StructEncoder<'_, '_> {
    type Ok = ();
    type Error = CodecError;

    fn serialize_element<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<()> {
        value.serialize(&mut *self.enc)
    }

    fn end(self) -> Result<()> {
        Ok(())
    }
}

impl SerializeTupleStruct for StructEncoder<'_, '_> {
    type Ok = ();
    type Error = CodecError;

    fn serialize_field<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<()> {
        value.serialize(&mut *self.enc)
    }

    fn end(self) -> Result<()> {
        Ok(())
    }
}

impl SerializeTupleVariant for StructEncoder<'_, '_> {
    type Ok = ();
    type Error = CodecError;

    fn serialize_field<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<()> {
        value.serialize(&mut *self.enc)
    }

    fn end(self) -> Result<()> {
        Ok(())
    }
}

impl SerializeStruct for StructEncoder<'_, '_> {
    type Ok = ();
    type Error = CodecError;

    fn serialize_field<T: Serialize + ?Sized>(
        &mut self,
        key: &'static str,
        value: &T,
    ) -> Result<()> {
        self.enc.w_str(key)?;
        value.serialize(&mut *self.enc)
    }

    fn end(self) -> Result<()> {
        Ok(())
    }
}

impl SerializeStructVariant for StructEncoder<'_, '_> {
    type Ok = ();
    type Error = CodecError;

    fn serialize_field<T: Serialize + ?Sized>(
        &mut self,
        key: &'static str,
        value: &T,
    ) -> Result<()> {
        self.enc.w_str(key)?;
        value.serialize(&mut *self.enc)
    }

    fn end(self) -> Result<()> {
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Decoder (non-generic wire primitives compiled once in this crate)
// ---------------------------------------------------------------------------

struct Decoder<'de> {
    input: &'de [u8],
}

enum DecodedInt {
    Signed(i64),
    Unsigned(u64),
}

enum DecodedContainer {
    Array(usize),
    Map(usize),
}

enum DecodedEnum {
    Unit,
    Map,
}

impl<'de> Decoder<'de> {
    #[inline(never)]
    fn take(&mut self, n: usize) -> Result<&'de [u8]> {
        if self.input.len() < n {
            return Err(CodecError::unexpected_eof());
        }
        let (head, tail) = self.input.split_at(n);
        self.input = tail;
        Ok(head)
    }

    #[inline(never)]
    fn read_u8_raw(&mut self) -> Result<u8> {
        let bytes = self.take(1)?;
        Ok(bytes[0])
    }

    #[inline(never)]
    fn read_u16_raw(&mut self) -> Result<u16> {
        let bytes = self.take(2)?;
        Ok(u16::from_be_bytes([bytes[0], bytes[1]]))
    }

    #[inline(never)]
    fn read_u32_raw(&mut self) -> Result<u32> {
        let bytes = self.take(4)?;
        Ok(u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    #[inline(never)]
    fn read_u64_raw(&mut self) -> Result<u64> {
        let bytes = self.take(8)?;
        Ok(u64::from_be_bytes([
            bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
        ]))
    }

    #[inline(never)]
    fn peek_marker(&self) -> Result<Marker> {
        let &first = self.input.first().ok_or_else(CodecError::unexpected_eof)?;
        Ok(Marker::from_u8(first))
    }

    #[inline(never)]
    fn read_marker(&mut self) -> Result<Marker> {
        Ok(Marker::from_u8(self.read_u8_raw()?))
    }

    #[inline(never)]
    fn consume_nil(&mut self) -> Result<bool> {
        if self.peek_marker()? == Marker::Null {
            let _ = self.read_u8_raw()?;
            Ok(true)
        } else {
            Ok(false)
        }
    }

    #[inline(never)]
    fn read_bool(&mut self) -> Result<bool> {
        match self.read_marker()? {
            Marker::True => Ok(true),
            Marker::False => Ok(false),
            other => Err(CodecError::unexpected_marker("bool", other)),
        }
    }

    #[inline(never)]
    fn read_int(&mut self) -> Result<DecodedInt> {
        match self.read_marker()? {
            Marker::FixPos(v) => Ok(DecodedInt::Unsigned(u64::from(v))),
            Marker::FixNeg(v) => Ok(DecodedInt::Signed(i64::from(v))),
            Marker::U8 => Ok(DecodedInt::Unsigned(u64::from(self.read_u8_raw()?))),
            Marker::U16 => Ok(DecodedInt::Unsigned(u64::from(self.read_u16_raw()?))),
            Marker::U32 => Ok(DecodedInt::Unsigned(u64::from(self.read_u32_raw()?))),
            Marker::U64 => Ok(DecodedInt::Unsigned(self.read_u64_raw()?)),
            Marker::I8 => Ok(DecodedInt::Signed(i64::from(self.read_u8_raw()? as i8))),
            Marker::I16 => Ok(DecodedInt::Signed(i64::from(self.read_u16_raw()? as i16))),
            Marker::I32 => Ok(DecodedInt::Signed(i64::from(self.read_u32_raw()? as i32))),
            Marker::I64 => Ok(DecodedInt::Signed(self.read_u64_raw()? as i64)),
            other => Err(CodecError::unexpected_marker("integer", other)),
        }
    }

    #[inline(never)]
    fn read_i64(&mut self) -> Result<i64> {
        match self.read_int()? {
            DecodedInt::Signed(v) => Ok(v),
            DecodedInt::Unsigned(v) => {
                i64::try_from(v).map_err(|_| CodecError::msg(format!("integer {v} overflows i64")))
            }
        }
    }

    #[inline(never)]
    fn read_u64(&mut self) -> Result<u64> {
        match self.read_int()? {
            DecodedInt::Unsigned(v) => Ok(v),
            DecodedInt::Signed(v) => {
                u64::try_from(v).map_err(|_| CodecError::msg(format!("integer {v} underflows u64")))
            }
        }
    }

    #[inline(never)]
    fn read_i128(&mut self) -> Result<i128> {
        match self.peek_marker()? {
            Marker::Bin8 | Marker::Bin16 | Marker::Bin32 => {
                let bytes = self.read_bytes()?;
                let arr: [u8; 16] = bytes
                    .try_into()
                    .map_err(|_| CodecError::msg("expected 16-byte bin for i128"))?;
                Ok(i128::from_be_bytes(arr))
            }
            _ => match self.read_int()? {
                DecodedInt::Signed(v) => Ok(i128::from(v)),
                DecodedInt::Unsigned(v) => Ok(i128::from(v)),
            },
        }
    }

    #[inline(never)]
    fn read_u128(&mut self) -> Result<u128> {
        match self.peek_marker()? {
            Marker::Bin8 | Marker::Bin16 | Marker::Bin32 => {
                let bytes = self.read_bytes()?;
                let arr: [u8; 16] = bytes
                    .try_into()
                    .map_err(|_| CodecError::msg("expected 16-byte bin for u128"))?;
                Ok(u128::from_be_bytes(arr))
            }
            _ => Ok(u128::from(self.read_u64()?)),
        }
    }

    #[inline(never)]
    fn read_f32(&mut self) -> Result<f32> {
        match self.read_marker()? {
            Marker::F32 => Ok(f32::from_bits(self.read_u32_raw()?)),
            Marker::F64 => Ok(f64::from_bits(self.read_u64_raw()?) as f32),
            Marker::FixPos(v) => Ok(f32::from(v)),
            Marker::FixNeg(v) => Ok(f32::from(v)),
            Marker::U8 => Ok(f32::from(self.read_u8_raw()?)),
            Marker::U16 => Ok(f32::from(self.read_u16_raw()?)),
            Marker::U32 => Ok(self.read_u32_raw()? as f32),
            Marker::U64 => Ok(self.read_u64_raw()? as f32),
            Marker::I8 => Ok(f32::from(self.read_u8_raw()? as i8)),
            Marker::I16 => Ok(f32::from(self.read_u16_raw()? as i16)),
            Marker::I32 => Ok((self.read_u32_raw()? as i32) as f32),
            Marker::I64 => Ok((self.read_u64_raw()? as i64) as f32),
            other => Err(CodecError::unexpected_marker("f32", other)),
        }
    }

    #[inline(never)]
    fn read_f64(&mut self) -> Result<f64> {
        match self.read_marker()? {
            Marker::F64 => Ok(f64::from_bits(self.read_u64_raw()?)),
            Marker::F32 => Ok(f64::from(f32::from_bits(self.read_u32_raw()?))),
            Marker::FixPos(v) => Ok(f64::from(v)),
            Marker::FixNeg(v) => Ok(f64::from(v)),
            Marker::U8 => Ok(f64::from(self.read_u8_raw()?)),
            Marker::U16 => Ok(f64::from(self.read_u16_raw()?)),
            Marker::U32 => Ok(f64::from(self.read_u32_raw()?)),
            Marker::U64 => Ok(self.read_u64_raw()? as f64),
            Marker::I8 => Ok(f64::from(self.read_u8_raw()? as i8)),
            Marker::I16 => Ok(f64::from(self.read_u16_raw()? as i16)),
            Marker::I32 => Ok(f64::from(self.read_u32_raw()? as i32)),
            Marker::I64 => Ok((self.read_u64_raw()? as i64) as f64),
            other => Err(CodecError::unexpected_marker("f64", other)),
        }
    }

    #[inline(never)]
    fn read_str(&mut self) -> Result<&'de str> {
        let len = match self.read_marker()? {
            Marker::FixStr(n) => usize::from(n),
            Marker::Str8 => usize::from(self.read_u8_raw()?),
            Marker::Str16 => usize::from(self.read_u16_raw()?),
            Marker::Str32 => self.read_u32_raw()? as usize,
            other => return Err(CodecError::unexpected_marker("string", other)),
        };
        let bytes = self.take(len)?;
        std::str::from_utf8(bytes).map_err(|e| CodecError::msg(e.to_string()))
    }

    #[inline(never)]
    fn read_bytes(&mut self) -> Result<&'de [u8]> {
        let len = match self.read_marker()? {
            Marker::Bin8 => usize::from(self.read_u8_raw()?),
            Marker::Bin16 => usize::from(self.read_u16_raw()?),
            Marker::Bin32 => self.read_u32_raw()? as usize,
            Marker::FixStr(n) => usize::from(n),
            Marker::Str8 => usize::from(self.read_u8_raw()?),
            Marker::Str16 => usize::from(self.read_u16_raw()?),
            Marker::Str32 => self.read_u32_raw()? as usize,
            other => return Err(CodecError::unexpected_marker("bytes", other)),
        };
        self.take(len)
    }

    #[inline(never)]
    fn read_array_len(&mut self) -> Result<usize> {
        match self.read_marker()? {
            Marker::FixArray(n) => Ok(usize::from(n)),
            Marker::Array16 => Ok(usize::from(self.read_u16_raw()?)),
            Marker::Array32 => Ok(self.read_u32_raw()? as usize),
            other => Err(CodecError::unexpected_marker("array", other)),
        }
    }

    #[inline(never)]
    fn read_map_len(&mut self) -> Result<usize> {
        match self.read_marker()? {
            Marker::FixMap(n) => Ok(usize::from(n)),
            Marker::Map16 => Ok(usize::from(self.read_u16_raw()?)),
            Marker::Map32 => Ok(self.read_u32_raw()? as usize),
            other => Err(CodecError::unexpected_marker("map", other)),
        }
    }

    #[inline(never)]
    fn read_struct_container(&mut self) -> Result<DecodedContainer> {
        match self.read_marker()? {
            Marker::FixMap(n) => Ok(DecodedContainer::Map(usize::from(n))),
            Marker::Map16 => Ok(DecodedContainer::Map(usize::from(self.read_u16_raw()?))),
            Marker::Map32 => Ok(DecodedContainer::Map(self.read_u32_raw()? as usize)),
            Marker::FixArray(n) => Ok(DecodedContainer::Array(usize::from(n))),
            Marker::Array16 => Ok(DecodedContainer::Array(usize::from(self.read_u16_raw()?))),
            Marker::Array32 => Ok(DecodedContainer::Array(self.read_u32_raw()? as usize)),
            other => Err(CodecError::unexpected_marker("struct map or array", other)),
        }
    }

    #[inline(never)]
    fn read_enum_kind(&mut self) -> Result<DecodedEnum> {
        match self.peek_marker()? {
            Marker::FixStr(_) | Marker::Str8 | Marker::Str16 | Marker::Str32 => {
                Ok(DecodedEnum::Unit)
            }
            Marker::FixPos(_) | Marker::U8 | Marker::U16 | Marker::U32 => Ok(DecodedEnum::Unit),
            Marker::FixMap(_) | Marker::Map16 | Marker::Map32 => {
                let len = self.read_map_len()?;
                if len != 1 {
                    return Err(CodecError::msg(format!(
                        "expected 1-entry map for enum, got {len}"
                    )));
                }
                Ok(DecodedEnum::Map)
            }
            other => Err(CodecError::unexpected_marker("enum", other)),
        }
    }

    #[inline(never)]
    fn read_unit(&mut self) -> Result<()> {
        match self.read_marker()? {
            Marker::Null | Marker::FixArray(0) => Ok(()),
            other => Err(CodecError::unexpected_marker("unit", other)),
        }
    }

    #[inline(never)]
    fn skip_value(&mut self) -> Result<()> {
        let mut remaining = 1usize;
        while remaining > 0 {
            remaining -= 1;
            match self.read_marker()? {
                Marker::Null
                | Marker::True
                | Marker::False
                | Marker::FixPos(_)
                | Marker::FixNeg(_) => {}
                Marker::U8 | Marker::I8 => {
                    self.take(1)?;
                }
                Marker::U16 | Marker::I16 => {
                    self.take(2)?;
                }
                Marker::U32 | Marker::I32 | Marker::F32 => {
                    self.take(4)?;
                }
                Marker::U64 | Marker::I64 | Marker::F64 => {
                    self.take(8)?;
                }
                Marker::FixStr(n) => {
                    self.take(usize::from(n))?;
                }
                Marker::Str8 | Marker::Bin8 => {
                    let n = usize::from(self.read_u8_raw()?);
                    self.take(n)?;
                }
                Marker::Str16 | Marker::Bin16 => {
                    let n = usize::from(self.read_u16_raw()?);
                    self.take(n)?;
                }
                Marker::Str32 | Marker::Bin32 => {
                    let n = self.read_u32_raw()? as usize;
                    self.take(n)?;
                }
                Marker::FixArray(n) => remaining += usize::from(n),
                Marker::Array16 => remaining += usize::from(self.read_u16_raw()?),
                Marker::Array32 => remaining += self.read_u32_raw()? as usize,
                Marker::FixMap(n) => remaining += usize::from(n) * 2,
                Marker::Map16 => remaining += usize::from(self.read_u16_raw()?) * 2,
                Marker::Map32 => remaining += (self.read_u32_raw()? as usize) * 2,
                Marker::FixExt1 => {
                    self.take(2)?;
                }
                Marker::FixExt2 => {
                    self.take(3)?;
                }
                Marker::FixExt4 => {
                    self.take(5)?;
                }
                Marker::FixExt8 => {
                    self.take(9)?;
                }
                Marker::FixExt16 => {
                    self.take(17)?;
                }
                Marker::Ext8 => {
                    let n = usize::from(self.read_u8_raw()?);
                    self.take(1 + n)?;
                }
                Marker::Ext16 => {
                    let n = usize::from(self.read_u16_raw()?);
                    self.take(1 + n)?;
                }
                Marker::Ext32 => {
                    let n = self.read_u32_raw()? as usize;
                    self.take(1 + n)?;
                }
                Marker::Reserved => return Err(CodecError::msg("reserved MessagePack marker")),
            }
        }
        Ok(())
    }
}

struct SeqDecoder<'a, 'de> {
    de: &'a mut Decoder<'de>,
    remaining: usize,
}

impl<'de> SeqAccess<'de> for SeqDecoder<'_, 'de> {
    type Error = CodecError;

    fn next_element_seed<T: DeserializeSeed<'de>>(&mut self, seed: T) -> Result<Option<T::Value>> {
        if self.remaining == 0 {
            return Ok(None);
        }
        self.remaining -= 1;
        seed.deserialize(&mut *self.de).map(Some)
    }

    fn size_hint(&self) -> Option<usize> {
        Some(self.remaining)
    }
}

struct MapDecoder<'a, 'de> {
    de: &'a mut Decoder<'de>,
    remaining: usize,
}

impl<'de> MapAccess<'de> for MapDecoder<'_, 'de> {
    type Error = CodecError;

    fn next_key_seed<K: DeserializeSeed<'de>>(&mut self, seed: K) -> Result<Option<K::Value>> {
        if self.remaining == 0 {
            return Ok(None);
        }
        self.remaining -= 1;
        seed.deserialize(&mut *self.de).map(Some)
    }

    fn next_value_seed<V: DeserializeSeed<'de>>(&mut self, seed: V) -> Result<V::Value> {
        seed.deserialize(&mut *self.de)
    }

    fn size_hint(&self) -> Option<usize> {
        Some(self.remaining)
    }
}

struct EnumDecoder<'a, 'de> {
    de: &'a mut Decoder<'de>,
    kind: DecodedEnum,
}

impl<'de> EnumAccess<'de> for EnumDecoder<'_, 'de> {
    type Error = CodecError;
    type Variant = Self;

    fn variant_seed<V: DeserializeSeed<'de>>(self, seed: V) -> Result<(V::Value, Self::Variant)> {
        let variant = seed.deserialize(&mut *self.de)?;
        Ok((variant, self))
    }
}

impl<'de> VariantAccess<'de> for EnumDecoder<'_, 'de> {
    type Error = CodecError;

    fn unit_variant(self) -> Result<()> {
        match self.kind {
            DecodedEnum::Unit => Ok(()),
            DecodedEnum::Map => self.de.read_unit(),
        }
    }

    fn newtype_variant_seed<T: DeserializeSeed<'de>>(self, seed: T) -> Result<T::Value> {
        seed.deserialize(&mut *self.de)
    }

    fn tuple_variant<V: Visitor<'de>>(self, _len: usize, visitor: V) -> Result<V::Value> {
        de::Deserializer::deserialize_seq(&mut *self.de, visitor)
    }

    fn struct_variant<V: Visitor<'de>>(
        self,
        fields: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value> {
        de::Deserializer::deserialize_struct(&mut *self.de, "", fields, visitor)
    }
}

impl<'de> de::Deserializer<'de> for &mut Decoder<'de> {
    type Error = CodecError;

    fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
        match self.peek_marker()? {
            Marker::Null => {
                self.read_u8_raw()?;
                visitor.visit_unit()
            }
            Marker::True | Marker::False => visitor.visit_bool(self.read_bool()?),
            Marker::FixPos(_) | Marker::U8 | Marker::U16 | Marker::U32 | Marker::U64 => {
                visitor.visit_u64(self.read_u64()?)
            }
            Marker::FixNeg(_) | Marker::I8 | Marker::I16 | Marker::I32 | Marker::I64 => {
                visitor.visit_i64(self.read_i64()?)
            }
            Marker::F32 => visitor.visit_f32(self.read_f32()?),
            Marker::F64 => visitor.visit_f64(self.read_f64()?),
            Marker::FixStr(_) | Marker::Str8 | Marker::Str16 | Marker::Str32 => {
                visitor.visit_borrowed_str(self.read_str()?)
            }
            Marker::Bin8 | Marker::Bin16 | Marker::Bin32 => {
                visitor.visit_borrowed_bytes(self.read_bytes()?)
            }
            Marker::FixArray(_) | Marker::Array16 | Marker::Array32 => {
                let remaining = self.read_array_len()?;
                visitor.visit_seq(SeqDecoder {
                    de: self,
                    remaining,
                })
            }
            Marker::FixMap(_) | Marker::Map16 | Marker::Map32 => {
                let remaining = self.read_map_len()?;
                visitor.visit_map(MapDecoder {
                    de: self,
                    remaining,
                })
            }
            other => Err(CodecError::unexpected_marker("MessagePack value", other)),
        }
    }

    fn deserialize_bool<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
        visitor.visit_bool(self.read_bool()?)
    }

    fn deserialize_i8<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
        let v = self.read_i64()?;
        visitor.visit_i8(i8::try_from(v).map_err(|_| CodecError::msg("i8 out of range"))?)
    }

    fn deserialize_i16<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
        let v = self.read_i64()?;
        visitor.visit_i16(i16::try_from(v).map_err(|_| CodecError::msg("i16 out of range"))?)
    }

    fn deserialize_i32<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
        let v = self.read_i64()?;
        visitor.visit_i32(i32::try_from(v).map_err(|_| CodecError::msg("i32 out of range"))?)
    }

    fn deserialize_i64<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
        visitor.visit_i64(self.read_i64()?)
    }

    fn deserialize_i128<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
        visitor.visit_i128(self.read_i128()?)
    }

    fn deserialize_u8<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
        let v = self.read_u64()?;
        visitor.visit_u8(u8::try_from(v).map_err(|_| CodecError::msg("u8 out of range"))?)
    }

    fn deserialize_u16<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
        let v = self.read_u64()?;
        visitor.visit_u16(u16::try_from(v).map_err(|_| CodecError::msg("u16 out of range"))?)
    }

    fn deserialize_u32<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
        let v = self.read_u64()?;
        visitor.visit_u32(u32::try_from(v).map_err(|_| CodecError::msg("u32 out of range"))?)
    }

    fn deserialize_u64<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
        visitor.visit_u64(self.read_u64()?)
    }

    fn deserialize_u128<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
        visitor.visit_u128(self.read_u128()?)
    }

    fn deserialize_f32<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
        visitor.visit_f32(self.read_f32()?)
    }

    fn deserialize_f64<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
        visitor.visit_f64(self.read_f64()?)
    }

    fn deserialize_char<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
        visitor.visit_borrowed_str(self.read_str()?)
    }

    fn deserialize_str<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
        visitor.visit_borrowed_str(self.read_str()?)
    }

    fn deserialize_string<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
        visitor.visit_borrowed_str(self.read_str()?)
    }

    fn deserialize_bytes<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
        match self.peek_marker()? {
            Marker::FixArray(_) | Marker::Array16 | Marker::Array32 => {
                self.deserialize_seq(visitor)
            }
            _ => visitor.visit_borrowed_bytes(self.read_bytes()?),
        }
    }

    fn deserialize_byte_buf<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
        self.deserialize_bytes(visitor)
    }

    fn deserialize_option<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
        if self.consume_nil()? {
            visitor.visit_none()
        } else {
            visitor.visit_some(self)
        }
    }

    fn deserialize_unit<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
        self.read_unit()?;
        visitor.visit_unit()
    }

    fn deserialize_unit_struct<V: Visitor<'de>>(
        self,
        _name: &'static str,
        visitor: V,
    ) -> Result<V::Value> {
        self.read_unit()?;
        visitor.visit_unit()
    }

    fn deserialize_newtype_struct<V: Visitor<'de>>(
        self,
        _name: &'static str,
        visitor: V,
    ) -> Result<V::Value> {
        visitor.visit_newtype_struct(self)
    }

    fn deserialize_seq<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
        match self.peek_marker()? {
            Marker::Bin8 | Marker::Bin16 | Marker::Bin32 => {
                visitor.visit_borrowed_bytes(self.read_bytes()?)
            }
            _ => {
                let remaining = self.read_array_len()?;
                visitor.visit_seq(SeqDecoder {
                    de: self,
                    remaining,
                })
            }
        }
    }

    fn deserialize_tuple<V: Visitor<'de>>(self, _len: usize, visitor: V) -> Result<V::Value> {
        self.deserialize_seq(visitor)
    }

    fn deserialize_tuple_struct<V: Visitor<'de>>(
        self,
        _name: &'static str,
        _len: usize,
        visitor: V,
    ) -> Result<V::Value> {
        self.deserialize_seq(visitor)
    }

    fn deserialize_map<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
        let remaining = self.read_map_len()?;
        visitor.visit_map(MapDecoder {
            de: self,
            remaining,
        })
    }

    fn deserialize_struct<V: Visitor<'de>>(
        self,
        _name: &'static str,
        _fields: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value> {
        match self.read_struct_container()? {
            DecodedContainer::Map(remaining) => visitor.visit_map(MapDecoder {
                de: self,
                remaining,
            }),
            DecodedContainer::Array(remaining) => visitor.visit_seq(SeqDecoder {
                de: self,
                remaining,
            }),
        }
    }

    fn deserialize_enum<V: Visitor<'de>>(
        self,
        _name: &'static str,
        _variants: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value> {
        let kind = self.read_enum_kind()?;
        visitor.visit_enum(EnumDecoder { de: self, kind })
    }

    fn deserialize_identifier<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
        match self.peek_marker()? {
            Marker::FixPos(_) | Marker::U8 | Marker::U16 | Marker::U32 | Marker::U64 => {
                visitor.visit_u64(self.read_u64()?)
            }
            _ => visitor.visit_borrowed_str(self.read_str()?),
        }
    }

    fn deserialize_ignored_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
        self.skip_value()?;
        visitor.visit_unit()
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use serde::{Deserialize, Serialize};
    use swlsp_syntax::{TextRange, TextSize};

    use super::*;

    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    struct UnitStruct;

    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    struct Newtype(String);

    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    struct TupleStruct(u32, bool);

    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    enum SampleEnum {
        Unit,
        Newtype(i32),
        Tuple(String, u16),
        Struct { flag: bool, range: TextRange },
    }

    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    struct Complex {
        b: bool,
        i8_v: i8,
        i16_v: i16,
        i32_v: i32,
        i64_v: i64,
        u8_v: u8,
        u16_v: u16,
        u32_v: u32,
        u64_v: u64,
        f32_v: f32,
        f64_v: f64,
        ch: char,
        text: String,
        opt_some: Option<String>,
        opt_none: Option<u32>,
        unit_s: UnitStruct,
        newtype: Newtype,
        tuple_s: TupleStruct,
        enums: Vec<SampleEnum>,
        map: BTreeMap<String, Vec<u8>>,
        range: TextRange,
        json: serde_json::Value,
    }

    #[test]
    fn matches_rmp_serde_write_named_and_from_slice_byte_for_byte() {
        let sample = Complex {
            b: true,
            i8_v: -42,
            i16_v: -1024,
            i32_v: -100_000,
            i64_v: -9_000_000_000,
            u8_v: 200,
            u16_v: 50_000,
            u32_v: 3_000_000_000,
            u64_v: u64::MAX - 7,
            f32_v: 1.5,
            f64_v: -42.25,
            ch: 'ä',
            text: "Shopware Twig".into(),
            opt_some: Some("present".into()),
            opt_none: None,
            unit_s: UnitStruct,
            newtype: Newtype("wrapped".into()),
            tuple_s: TupleStruct(7, false),
            enums: vec![
                SampleEnum::Unit,
                SampleEnum::Newtype(-9),
                SampleEnum::Tuple("xy".into(), 512),
                SampleEnum::Struct {
                    flag: true,
                    range: TextRange::new(TextSize::from(3), TextSize::from(19)),
                },
            ],
            map: BTreeMap::from([("a".into(), vec![1, 2, 3]), ("b".into(), Vec::new())]),
            range: TextRange::new(TextSize::from(10), TextSize::from(25)),
            json: serde_json::json!({"k": [1, true, null, "s"]}),
        };

        let mut ours = Vec::new();
        write_named(&mut ours, &sample).unwrap();
        let mut rmp_bytes = Vec::new();
        rmp_serde::encode::write_named(&mut rmp_bytes, &sample).unwrap();
        assert_eq!(ours, rmp_bytes);

        let decoded_ours: Complex = from_slice(&ours).unwrap();
        assert_eq!(decoded_ours, sample);
        let decoded_from_rmp: Complex = from_slice(&rmp_bytes).unwrap();
        assert_eq!(decoded_from_rmp, sample);
        let decoded_rmp_from_ours: Complex = rmp_serde::from_slice(&ours).unwrap();
        assert_eq!(decoded_rmp_from_ours, sample);
    }

    #[test]
    fn skips_unknown_fields_and_decodes_rmp_serde_positional_structs() {
        #[derive(Serialize)]
        struct Old {
            a: String,
            extra: BTreeMap<String, Vec<Option<i64>>>,
            b: u32,
        }
        #[derive(Debug, PartialEq, Deserialize)]
        struct New {
            a: String,
            b: u32,
            #[serde(default)]
            c: bool,
        }
        let old = Old {
            a: "hello".into(),
            extra: BTreeMap::from([("x".into(), vec![Some(1), None, Some(-5)])]),
            b: 99,
        };
        let mut encoded = Vec::new();
        rmp_serde::encode::write_named(&mut encoded, &old).unwrap();
        let decoded: New = from_slice(&encoded).unwrap();
        assert_eq!(
            decoded,
            New {
                a: "hello".into(),
                b: 99,
                c: false,
            }
        );

        let positional = rmp_serde::to_vec(&("hi", 7u32, true)).unwrap();
        let decoded: New = from_slice(&positional).unwrap();
        assert_eq!(
            decoded,
            New {
                a: "hi".into(),
                b: 7,
                c: true,
            }
        );
    }
}
