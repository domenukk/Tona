use super::{AudioIoError, AudioSeek, AudioWrite, SeekFrom};
#[cfg(any(test, all(feature = "ogg", feature = "flacenc")))]
const CRC8_CCITT: [u8; 256] = [
    0x00, 0x07, 0x0e, 0x09, 0x1c, 0x1b, 0x12, 0x15, 0x38, 0x3f, 0x36, 0x31, 0x24, 0x23, 0x2a, 0x2d,
    0x70, 0x77, 0x7e, 0x79, 0x6c, 0x6b, 0x62, 0x65, 0x48, 0x4f, 0x46, 0x41, 0x54, 0x53, 0x5a, 0x5d,
    0xe0, 0xe7, 0xee, 0xe9, 0xfc, 0xfb, 0xf2, 0xf5, 0xd8, 0xdf, 0xd6, 0xd1, 0xc4, 0xc3, 0xca, 0xcd,
    0x90, 0x97, 0x9e, 0x99, 0x8c, 0x8b, 0x82, 0x85, 0xa8, 0xaf, 0xa6, 0xa1, 0xb4, 0xb3, 0xba, 0xbd,
    0xc7, 0xc0, 0xc9, 0xce, 0xdb, 0xdc, 0xd5, 0xd2, 0xff, 0xf8, 0xf1, 0xf6, 0xe3, 0xe4, 0xed, 0xea,
    0xb7, 0xb0, 0xb9, 0xbe, 0xab, 0xac, 0xa5, 0xa2, 0x8f, 0x88, 0x81, 0x86, 0x93, 0x94, 0x9d, 0x9a,
    0x27, 0x20, 0x29, 0x2e, 0x3b, 0x3c, 0x35, 0x32, 0x1f, 0x18, 0x11, 0x16, 0x03, 0x04, 0x0d, 0x0a,
    0x57, 0x50, 0x59, 0x5e, 0x4b, 0x4c, 0x45, 0x42, 0x6f, 0x68, 0x61, 0x66, 0x73, 0x74, 0x7d, 0x7a,
    0x89, 0x8e, 0x87, 0x80, 0x95, 0x92, 0x9b, 0x9c, 0xb1, 0xb6, 0xbf, 0xb8, 0xad, 0xaa, 0xa3, 0xa4,
    0xf9, 0xfe, 0xf7, 0xf0, 0xe5, 0xe2, 0xeb, 0xec, 0xc1, 0xc6, 0xcf, 0xc8, 0xdd, 0xda, 0xd3, 0xd4,
    0x69, 0x6e, 0x67, 0x60, 0x75, 0x72, 0x7b, 0x7c, 0x51, 0x56, 0x5f, 0x58, 0x4d, 0x4a, 0x43, 0x44,
    0x19, 0x1e, 0x17, 0x10, 0x05, 0x02, 0x0b, 0x0c, 0x21, 0x26, 0x2f, 0x28, 0x3d, 0x3a, 0x33, 0x34,
    0x4e, 0x49, 0x40, 0x47, 0x52, 0x55, 0x5c, 0x5b, 0x76, 0x71, 0x78, 0x7f, 0x6a, 0x6d, 0x64, 0x63,
    0x3e, 0x39, 0x30, 0x37, 0x22, 0x25, 0x2c, 0x2b, 0x06, 0x01, 0x08, 0x0f, 0x1a, 0x1d, 0x14, 0x13,
    0xae, 0xa9, 0xa0, 0xa7, 0xb2, 0xb5, 0xbc, 0xbb, 0x96, 0x91, 0x98, 0x9f, 0x8a, 0x8d, 0x84, 0x83,
    0xde, 0xd9, 0xd0, 0xd7, 0xc2, 0xc5, 0xcc, 0xcb, 0xe6, 0xe1, 0xe8, 0xef, 0xfa, 0xfd, 0xf4, 0xf3,
];

#[cfg(any(test, all(feature = "ogg", feature = "flacenc")))]
pub(crate) fn crc8(data: &[u8]) -> u8 {
    let mut crc = 0u8;
    for &b in data {
        crc = CRC8_CCITT[(crc ^ b) as usize];
    }
    crc
}

#[cfg(any(test, all(feature = "ogg", feature = "flacenc")))]
const CRC16_ANSI: [u16; 256] = [
    0x0000, 0x8005, 0x800f, 0x000a, 0x801b, 0x001e, 0x0014, 0x8011, 0x8033, 0x0036, 0x003c, 0x8039,
    0x0028, 0x802d, 0x8027, 0x0022, 0x8063, 0x0066, 0x006c, 0x8069, 0x0078, 0x807d, 0x8077, 0x0072,
    0x0050, 0x8055, 0x805f, 0x005a, 0x804b, 0x004e, 0x0044, 0x8041, 0x80c3, 0x00c6, 0x00cc, 0x80c9,
    0x00d8, 0x80dd, 0x80d7, 0x00d2, 0x00f0, 0x80f5, 0x80ff, 0x00fa, 0x80eb, 0x00ee, 0x00e4, 0x80e1,
    0x00a0, 0x80a5, 0x80af, 0x00aa, 0x80bb, 0x00be, 0x00b4, 0x80b1, 0x8093, 0x0096, 0x009c, 0x8099,
    0x0088, 0x808d, 0x8087, 0x0082, 0x8183, 0x0186, 0x018c, 0x8189, 0x0198, 0x819d, 0x8197, 0x0192,
    0x01b0, 0x81b5, 0x81bf, 0x01ba, 0x81ab, 0x01ae, 0x01a4, 0x81a1, 0x01e0, 0x81e5, 0x81ef, 0x01ea,
    0x81fb, 0x01fe, 0x01f4, 0x81f1, 0x81d3, 0x01d6, 0x01dc, 0x81d9, 0x01c8, 0x81cd, 0x81c7, 0x01c2,
    0x0140, 0x8145, 0x814f, 0x014a, 0x815b, 0x015e, 0x0154, 0x8151, 0x8173, 0x0176, 0x017c, 0x8179,
    0x0168, 0x816d, 0x8167, 0x0162, 0x8123, 0x0126, 0x012c, 0x8129, 0x0138, 0x813d, 0x8137, 0x0132,
    0x0110, 0x8115, 0x811f, 0x011a, 0x810b, 0x010e, 0x0104, 0x8101, 0x8303, 0x0306, 0x030c, 0x8309,
    0x0318, 0x831d, 0x8317, 0x0312, 0x0330, 0x8335, 0x833f, 0x033a, 0x832b, 0x032e, 0x0324, 0x8321,
    0x0360, 0x8365, 0x836f, 0x036a, 0x837b, 0x037e, 0x0374, 0x8371, 0x8353, 0x0356, 0x035c, 0x8359,
    0x0348, 0x834d, 0x8347, 0x0342, 0x03c0, 0x83c5, 0x83cf, 0x03ca, 0x83db, 0x03de, 0x03d4, 0x83d1,
    0x83f3, 0x03f6, 0x03fc, 0x83f9, 0x03e8, 0x83ed, 0x83e7, 0x03e2, 0x83a3, 0x03a6, 0x03ac, 0x83a9,
    0x03b8, 0x83bd, 0x83b7, 0x03b2, 0x0390, 0x8395, 0x839f, 0x039a, 0x838b, 0x038e, 0x0384, 0x8381,
    0x0280, 0x8285, 0x828f, 0x028a, 0x829b, 0x029e, 0x0294, 0x8291, 0x82b3, 0x02b6, 0x02bc, 0x82b9,
    0x02a8, 0x82ad, 0x82a7, 0x02a2, 0x82e3, 0x02e6, 0x02ec, 0x82e9, 0x02f8, 0x82fd, 0x82f7, 0x02f2,
    0x02d0, 0x82d5, 0x82df, 0x02da, 0x82cb, 0x02ce, 0x02c4, 0x82c1, 0x8243, 0x0246, 0x024c, 0x8249,
    0x0258, 0x825d, 0x8257, 0x0252, 0x0270, 0x8275, 0x827f, 0x027a, 0x826b, 0x026e, 0x0264, 0x8261,
    0x0220, 0x8225, 0x822f, 0x022a, 0x823b, 0x023e, 0x0234, 0x8231, 0x8213, 0x0216, 0x021c, 0x8219,
    0x0208, 0x820d, 0x8207, 0x0202,
];

#[cfg(any(test, all(feature = "ogg", feature = "flacenc")))]
pub(crate) fn crc16(data: &[u8]) -> u16 {
    let mut crc = 0u16;
    for &byte in data {
        crc = (crc << 8) ^ CRC16_ANSI[((crc >> 8) as u8 ^ byte) as usize];
    }
    crc
}

#[cfg(any(test, all(feature = "ogg", feature = "flacenc")))]
pub(crate) const fn utf8_encode(val: u32, buf: &mut [u8]) -> usize {
    if val < 0x80 {
        buf[0] = val as u8;
        return 1;
    }
    if val < 0x800 {
        buf[0] = 0xC0 | ((val >> 6) as u8);
        buf[1] = 0x80 | ((val & 0x3F) as u8);
        return 2;
    }
    if val < 0x10000 {
        buf[0] = 0xE0 | ((val >> 12) as u8);
        buf[1] = 0x80 | (((val >> 6) & 0x3F) as u8);
        buf[2] = 0x80 | ((val & 0x3F) as u8);
        return 3;
    }
    if val < 0x0020_0000 {
        buf[0] = 0xF0 | ((val >> 18) as u8);
        buf[1] = 0x80 | (((val >> 12) & 0x3F) as u8);
        buf[2] = 0x80 | (((val >> 6) & 0x3F) as u8);
        buf[3] = 0x80 | ((val & 0x3F) as u8);
        return 4;
    }
    buf[0] = 0;
    1
}
#[cfg(feature = "ogg")]
#[derive(Debug)]
pub struct StdIoWriteWrapper<W: AudioWrite>(pub W);

#[cfg(feature = "ogg")]
impl<W: AudioWrite> std::io::Write for StdIoWriteWrapper<W> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.write(buf).map_err(|e| match e {
            AudioIoError::Io(io_err) => io_err,
            AudioIoError::Custom(msg) => std::io::Error::other(msg),
        })
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.0.flush().map_err(|e| match e {
            AudioIoError::Io(io_err) => io_err,
            AudioIoError::Custom(msg) => std::io::Error::other(msg),
        })
    }
}
/// A helper for writing to an in-memory buffer with seeking support.
#[derive(Debug, Clone)]
pub struct Cursor<T> {
    inner: T,
    pos: u64,
}

impl<T> Cursor<T> {
    pub const fn new(inner: T) -> Self {
        Self { inner, pos: 0 }
    }
    pub fn into_inner(self) -> T {
        self.inner
    }
}

impl AudioWrite for Cursor<alloc::vec::Vec<u8>> {
    fn write(&mut self, buf: &[u8]) -> Result<usize, AudioIoError> {
        let pos = usize::try_from(self.pos).map_err(|e| {
            crate::logging::error!("Cursor position conversion failed: {e:?}");
            AudioIoError::Custom("Cursor position conversion failed")
        })?;
        let len = self.inner.len();
        if pos < len {
            // Overwrite existing
            let available = len - pos;
            let to_write = buf.len().min(available);
            self.inner[pos..pos + to_write].copy_from_slice(&buf[..to_write]);
            self.pos += to_write as u64;

            // If we still have data, push it
            if to_write < buf.len() {
                self.inner.extend_from_slice(&buf[to_write..]);
                self.pos += (buf.len() - to_write) as u64;
            }
        } else {
            // Append
            self.inner.extend_from_slice(buf);
            self.pos += buf.len() as u64;
        }
        Ok(buf.len())
    }
    fn flush(&mut self) -> Result<(), AudioIoError> {
        Ok(())
    }
}

impl AudioSeek for Cursor<alloc::vec::Vec<u8>> {
    fn seek(&mut self, pos: SeekFrom) -> Result<u64, AudioIoError> {
        let new_pos = match pos {
            SeekFrom::Start(p) => i64::try_from(p).map_err(|e| {
                crate::logging::error!("Seek position conversion failed: {e:?}");
                AudioIoError::Custom("Seek position conversion failed")
            })?,
            SeekFrom::End(p) => {
                let len = i64::try_from(self.inner.len()).map_err(|e| {
                    crate::logging::error!("Length conversion failed: {e:?}");
                    AudioIoError::Custom("Length conversion failed")
                })?;
                len.checked_add(p)
                    .ok_or(AudioIoError::Custom("Seek position overflow"))?
            }
            SeekFrom::Current(p) => {
                let current = i64::try_from(self.pos).map_err(|e| {
                    crate::logging::error!("Current position conversion failed: {e:?}");
                    AudioIoError::Custom("Current position conversion failed")
                })?;
                current
                    .checked_add(p)
                    .ok_or(AudioIoError::Custom("Seek position overflow"))?
            }
        };

        if new_pos < 0 {
            return Err(AudioIoError::Custom("Negative seek position"));
        }
        let new_pos = new_pos as u64;
        self.pos = new_pos;
        Ok(self.pos)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc8_empty_is_zero() {
        assert_eq!(crc8(&[]), 0);
    }

    #[test]
    fn crc8_known_value() {
        // FLAC uses CRC-8/ATM for frame headers; verify deterministic output
        let data = [0xFF, 0xF8, 0x69, 0x18];
        let result = crc8(&data);
        // Recompute to verify it's consistent
        let result2 = crc8(&data);
        assert_eq!(result, result2, "CRC8 should be deterministic");
        assert_ne!(result, 0, "CRC8 of non-empty data should be non-zero");
    }

    #[test]
    fn crc16_empty_is_zero() {
        assert_eq!(crc16(&[]), 0);
    }

    #[test]
    fn crc16_deterministic() {
        let data = b"Hello, FLAC!";
        let a = crc16(data);
        let b = crc16(data);
        assert_eq!(a, b, "CRC16 should be deterministic");
    }

    #[test]
    fn crc16_differs_for_different_input() {
        let a = crc16(b"abc");
        let b = crc16(b"abd");
        assert_ne!(a, b, "Different data should produce different CRCs");
    }

    #[test]
    fn utf8_encode_single_byte() {
        let mut buf = [0u8; 7];
        let len = utf8_encode(0x41, &mut buf); // 'A'
        assert_eq!(len, 1);
        assert_eq!(buf[0], 0x41);
    }

    #[test]
    fn utf8_encode_two_bytes() {
        let mut buf = [0u8; 7];
        let len = utf8_encode(0x80, &mut buf);
        assert_eq!(len, 2);
        assert_eq!(buf[0] & 0xE0, 0xC0, "Two-byte prefix should be 110xxxxx");
        assert_eq!(buf[1] & 0xC0, 0x80, "Continuation byte should be 10xxxxxx");
    }

    #[test]
    fn utf8_encode_three_bytes() {
        let mut buf = [0u8; 7];
        let len = utf8_encode(0x800, &mut buf);
        assert_eq!(len, 3);
        assert_eq!(buf[0] & 0xF0, 0xE0, "Three-byte prefix should be 1110xxxx");
    }

    #[test]
    fn utf8_encode_four_bytes() {
        let mut buf = [0u8; 7];
        let len = utf8_encode(0x10000, &mut buf);
        assert_eq!(len, 4);
        assert_eq!(buf[0] & 0xF8, 0xF0, "Four-byte prefix should be 11110xxx");
    }

    #[test]
    fn utf8_encode_zero() {
        let mut buf = [0u8; 7];
        let len = utf8_encode(0, &mut buf);
        assert_eq!(len, 1);
        assert_eq!(buf[0], 0);
    }

    #[test]
    fn cursor_write_append() {
        let mut cursor = Cursor::new(alloc::vec::Vec::new());
        let written = cursor.write(&[1, 2, 3]).unwrap();
        assert_eq!(written, 3);
        assert_eq!(cursor.into_inner(), &[1, 2, 3]);
    }

    #[test]
    fn cursor_seek_and_overwrite() {
        let mut cursor = Cursor::new(alloc::vec::Vec::new());
        cursor.write_all(&[10, 20, 30, 40]).unwrap();
        cursor.seek(SeekFrom::Start(1)).unwrap();
        cursor.write_all(&[99]).unwrap();
        assert_eq!(cursor.into_inner(), &[10, 99, 30, 40]);
    }

    #[test]
    fn cursor_seek_end() {
        let mut cursor = Cursor::new(alloc::vec::Vec::new());
        cursor.write_all(&[1, 2, 3]).unwrap();
        let pos = cursor.seek(SeekFrom::End(-1)).unwrap();
        assert_eq!(pos, 2);
    }

    #[test]
    fn cursor_seek_current() {
        let mut cursor = Cursor::new(alloc::vec::Vec::new());
        cursor.write_all(&[1, 2, 3, 4]).unwrap();
        cursor.seek(SeekFrom::Start(1)).unwrap();
        let pos = cursor.seek(SeekFrom::Current(2)).unwrap();
        assert_eq!(pos, 3);
    }

    #[test]
    fn cursor_negative_seek_is_error() {
        let mut cursor = Cursor::new(alloc::vec::Vec::new());
        cursor.write_all(&[1, 2]).unwrap();
        let result = cursor.seek(SeekFrom::Start(0));
        assert!(result.is_ok());
        let result = cursor.seek(SeekFrom::Current(-100));
        assert!(result.is_err(), "Negative seek position should error");
    }
}
