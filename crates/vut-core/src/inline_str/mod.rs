//! Zero-allocation `#![no_std]` fixed-capacity UTF-8 inline string buffer.
//!
//! Designed for reactive HUD and UI text formatting (`Bind::res_fmt`) where live telemetry
//! updates every frame without allocating temporary `String` buffers on the heap.

use core::{
    cmp::Ordering,
    fmt::{self, Debug, Display, Write},
    hash::{Hash, Hasher},
    ops::Deref,
};

/// Stack-allocated UTF-8 string with fixed capacity `N` bytes and zero heap allocations.
#[derive(Clone, Copy)]
pub struct InlineStr<const N: usize> {
    buf: [u8; N],
    len: usize,
}

impl<const N: usize> Default for InlineStr<N> {
    fn default() -> Self {
        Self::new()
    }
}

impl<const N: usize> PartialEq for InlineStr<N> {
    fn eq(&self, other: &Self) -> bool {
        self.as_str() == other.as_str()
    }
}

impl<const N: usize> Eq for InlineStr<N> {}

impl<const N: usize> PartialEq<str> for InlineStr<N> {
    fn eq(&self, other: &str) -> bool {
        self.as_str() == other
    }
}

impl<const N: usize> PartialEq<&str> for InlineStr<N> {
    fn eq(&self, other: &&str) -> bool {
        self.as_str() == *other
    }
}

impl<const N: usize> Hash for InlineStr<N> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.as_str().hash(state);
    }
}

impl<const N: usize> PartialOrd for InlineStr<N> {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl<const N: usize> Ord for InlineStr<N> {
    fn cmp(&self, other: &Self) -> Ordering {
        self.as_str().cmp(other.as_str())
    }
}

impl<const N: usize> InlineStr<N> {
    /// Creates an empty inline string buffer.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            buf: [0; N],
            len: 0,
        }
    }

    /// Returns the active UTF-8 byte length.
    #[must_use]
    pub const fn len(&self) -> usize {
        self.len
    }

    /// Returns `true` when the buffer contains zero bytes.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Returns the maximum capacity in UTF-8 bytes.
    #[must_use]
    pub const fn capacity(&self) -> usize {
        N
    }

    /// Clears the buffer back to zero length without reallocating.
    pub const fn clear(&mut self) {
        self.len = 0;
    }

    /// Returns the buffered content as a UTF-8 string slice.
    #[must_use]
    pub fn as_str(&self) -> &str {
        let Some(slice) = self.buf.get(..self.len) else {
            return "";
        };
        core::str::from_utf8(slice).unwrap_or("")
    }

    /// Constructs an [`InlineStr`] copying as many complete UTF-8 characters from `text` as fit within `N` bytes.
    #[must_use]
    pub fn from_str_truncated(text: &str) -> Self {
        let mut out = Self::new();
        out.push_str(text);
        out
    }

    /// Appends as many complete UTF-8 characters from `text` as fit within `N` bytes via a single slice copy.
    pub fn push_str(&mut self, text: &str) {
        let rem = N.saturating_sub(self.len);
        if rem == 0 || text.is_empty() {
            return;
        }
        let copy_len = if text.len() <= rem {
            text.len()
        } else {
            let mut end = rem;
            while end > 0 && !text.is_char_boundary(end) {
                end -= 1;
            }
            end
        };
        if copy_len > 0
            && let Some(dst) = self.buf.get_mut(self.len..self.len + copy_len)
            && let Some(src) = text.as_bytes().get(..copy_len)
        {
            dst.copy_from_slice(src);
            self.len += copy_len;
        }
    }

    /// Appends a single UTF-8 character if it fits within remaining capacity.
    pub fn push_char(&mut self, ch: char) {
        let mut utf8_buf = [0_u8; 4];
        let encoded = ch.encode_utf8(&mut utf8_buf).as_bytes();
        if let Some(next_len) = self.len.checked_add(encoded.len())
            && let Some(dst) = self.buf.get_mut(self.len..next_len)
        {
            dst.copy_from_slice(encoded);
            self.len = next_len;
        }
    }
}

impl<const N: usize> Deref for InlineStr<N> {
    type Target = str;

    fn deref(&self) -> &Self::Target {
        self.as_str()
    }
}

impl<const N: usize> AsRef<str> for InlineStr<N> {
    fn as_ref(&self) -> &str {
        self.as_str()
    }
}

impl<const N: usize> Display for InlineStr<N> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl<const N: usize> Debug for InlineStr<N> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        Debug::fmt(self.as_str(), f)
    }
}

impl<const N: usize> Write for InlineStr<N> {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        self.push_str(s);
        Ok(())
    }

    fn write_char(&mut self, c: char) -> fmt::Result {
        self.push_char(c);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use core::fmt::Write as _;

    use super::InlineStr;

    #[test]
    fn inline_str_formats_truncates_and_compares_active_slice_only() {
        let mut a = InlineStr::<16>::new();
        assert!(a.is_empty());
        assert_eq!(a.capacity(), 16);
        a.push_str("LONG_PREVIOUS");
        a.clear();
        a.push_str("OK");

        let mut b = InlineStr::<16>::new();
        b.push_str("OK");
        assert_eq!(a, b, "stale bytes after clear() must not affect equality");
        assert_eq!(a, "OK");

        let mut tiny = InlineStr::<8>::new();
        assert!(write!(tiny, "A•B•C").is_ok());
        assert_eq!(tiny.as_str(), "A•B•");
        assert_eq!(tiny.len(), 8);
    }
}
