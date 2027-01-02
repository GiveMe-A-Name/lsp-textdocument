use lsp_types::{Position, PositionEncodingKind, Range, TextDocumentContentChangeEvent};

#[derive(Debug)]
pub struct FullTextDocument {
    language_id: String,
    version: i32,
    content: String,
    encoding: PositionEncodingKind,

    /// The value at index `i` in `line_offsets` is the index into `content`
    /// that is the start of line `i`. As such, the first element of
    /// `line_offsets` is always 0.
    line_offsets: Vec<u32>,
}

fn computed_line_offsets(text: &str, is_at_line_start: bool, text_offset: Option<u32>) -> Vec<u32> {
    let text_offset = text_offset.unwrap_or(0);
    let mut line_offsets = if is_at_line_start {
        vec![text_offset]
    } else {
        vec![]
    };

    let mut chars = text.char_indices().peekable();
    while let Some((idx, char)) = chars.next() {
        let idx: u32 = idx
            .try_into()
            .expect("The length of the text involved in the calculation is too long");
        if char == '\r' && chars.peek() == Some(&(idx as usize + 1, '\n')) {
            chars.next();
            line_offsets.push(text_offset + idx + 2);
        } else if char == '\n' || char == '\r' {
            line_offsets.push(text_offset + idx + 1);
        }
    }

    line_offsets
}

/// Strips a single trailing line ending (`\r\n`, `\n`, or `\r`) from a line slice.
/// Per LSP 3.17, positions are line-ending agnostic and clamp before the line terminator.
fn strip_line_ending(line: &str) -> &str {
    if let Some(stripped) = line.strip_suffix("\r\n") {
        stripped
    } else if let Some(stripped) = line.strip_suffix(['\n', '\r']) {
        stripped
    } else {
        line
    }
}

/// given a string (in UTF-8) and a byte offset, returns the offset in UTF-16 code units
///
/// for example, consider a string containing a single 4-byte emoji. 4-byte characters
/// in UTF-8 are supplementary plane characters that require two UTF-16 code units
/// (surrogate pairs).
///
/// in this example:
/// - offset 4 returns 2;
/// - offsets 1, 2 or 3 return 0, because they are not on a character boundary and round down;
/// - offset 5+ will return 2, the length of the string in UTF-16
fn line_offset_utf16(line: &str, offset: u32) -> u32 {
    let mut c = 0;
    for (idx, char) in line.char_indices() {
        if idx + char.len_utf8() > offset as usize || idx == offset as usize {
            break;
        }
        c += char.len_utf16() as u32;
    }
    c
}

fn line_offset_utf8(line: &str, offset: u32) -> u32 {
    offset.min(
        line
            .len()
            .try_into()
            .expect("The length of the text involved in the calculation is too long"),
    )
}

fn line_offset_utf32(line: &str, offset: u32) -> u32 {
    let mut c = 0;
    for (idx, ch) in line.char_indices() {
        if idx + ch.len_utf8() > offset as usize || idx == offset as usize {
            break;
        }
        c += 1;
    }
    c
}

fn units_to_byte_offset_utf16(line: &str, character: u32) -> u32 {
    let mut c = 0;
    for (idx, ch) in line.char_indices() {
        if c == character {
            return idx as u32;
        }
        let next = c + ch.len_utf16() as u32;
        if next > character {
            return idx as u32;
        }
        c = next;
    }
    line.len() as u32
}

fn units_to_byte_offset_utf8(line: &str, character: u32) -> u32 {
    character.min(
        line
            .len()
            .try_into()
            .expect("The length of the text involved in the calculation is too long"),
    )
}

fn units_to_byte_offset_utf32(line: &str, character: u32) -> u32 {
    let mut c = 0;
    for (idx, _ch) in line.char_indices() {
        if c == character {
            return idx as u32;
        }
        c += 1;
        if c > character {
            return idx as u32;
        }
    }
    line.len() as u32
}

fn bytes_to_units(line: &str, offset: u32, encoding: &PositionEncodingKind) -> u32 {
    if encoding == &PositionEncodingKind::UTF8 {
        line_offset_utf8(line, offset)
    } else if encoding == &PositionEncodingKind::UTF16 {
        line_offset_utf16(line, offset)
    } else {
        line_offset_utf32(line, offset)
    }
}

fn units_to_bytes(line: &str, character: u32, encoding: &PositionEncodingKind) -> u32 {
    if encoding == &PositionEncodingKind::UTF8 {
        units_to_byte_offset_utf8(line, character)
    } else if encoding == &PositionEncodingKind::UTF16 {
        units_to_byte_offset_utf16(line, character)
    } else {
        units_to_byte_offset_utf32(line, character)
    }
}

impl FullTextDocument {
    pub fn new(language_id: String, version: i32, content: String) -> Self {
        Self::new_with_encoding(language_id, version, content, PositionEncodingKind::UTF16)
    }

    /// Create a new text document with a specific position encoding
    ///
    /// This method allows you to create a text document with a specific position encoding
    /// for character positions. The encoding determines how character offsets are calculated
    /// and is important for proper LSP communication between client and server.
    ///
    /// Use this method instead of [`new()`](Self::new) when you need to use a position encoding
    /// other than UTF-16, or when you want to explicitly specify the encoding to match what
    /// was negotiated with the LSP client during initialization.
    ///
    /// # Arguments
    ///
    /// * `language_id` - The language identifier for the document (e.g., "rust", "javascript")
    /// * `version` - The version number of the document
    /// * `content` - The full text content of the document
    /// * `encoding` - The position encoding to use. Can be UTF-8, UTF-16, or UTF-32.
    ///
    /// # Position Encodings
    ///
    /// - **UTF-16**: The default encoding for backward compatibility with LSP 3.16 and earlier.
    ///   Each UTF-16 code unit counts as one position unit. Use [`new()`](Self::new) for this.
    /// - **UTF-8**: Each byte counts as one position unit. More efficient for ASCII-heavy text.
    /// - **UTF-32**: Each Unicode code point counts as one position unit.
    ///
    /// # Examples
    ///
    /// Basic usage with UTF-16 (default):
    ///
    /// ```
    /// use lsp_textdocument::FullTextDocument;
    /// use lsp_types::PositionEncodingKind;
    ///
    /// let doc = FullTextDocument::new_with_encoding(
    ///     "rust".to_string(),
    ///     1,
    ///     "fn main() {}".to_string(),
    ///     PositionEncodingKind::UTF16
    /// );
    /// ```
    ///
    /// Using UTF-8 encoding for better performance with ASCII text:
    ///
    /// ```
    /// use lsp_textdocument::FullTextDocument;
    /// use lsp_types::PositionEncodingKind;
    ///
    /// let doc = FullTextDocument::new_with_encoding(
    ///     "javascript".to_string(),
    ///     1,
    ///     "console.log('Hello');".to_string(),
    ///     PositionEncodingKind::UTF8
    /// );
    /// ```
    ///
    /// Using UTF-32 encoding where each Unicode code point is one unit:
    ///
    /// ```
    /// use lsp_textdocument::FullTextDocument;
    /// use lsp_types::PositionEncodingKind;
    ///
    /// let doc = FullTextDocument::new_with_encoding(
    ///     "plain".to_string(),
    ///     1,
    ///     "Hello 🦀 World".to_string(),
    ///     PositionEncodingKind::UTF32
    /// );
    /// ```
    pub fn new_with_encoding(
        language_id: String,
        version: i32,
        content: String,
        encoding: PositionEncodingKind,
    ) -> Self {
        let line_offsets = computed_line_offsets(&content, true, None);
        Self {
            language_id,
            version,
            content,
            encoding,
            line_offsets,
        }
    }

    pub fn update(&mut self, changes: &[TextDocumentContentChangeEvent], version: i32) {
        for change in changes {
            let TextDocumentContentChangeEvent { range, text, .. } = change;
            match range {
                Some(range) => {
                    // update content
                    let Range { start, end } = range;
                    let (start, start_offset) = self.find_canonical_position(start);
                    let (end, end_offset) = self.find_canonical_position(end);
                    assert!(
                        start_offset <= end_offset,
                        "Start offset must be less than end offset. {}:{} (offset {}) is not <= {}:{} (offset {})",
                        start.line, start.character, start_offset,
                        end.line, end.character, end_offset
                    );
                    self.content
                        .replace_range((start_offset as usize)..(end_offset as usize), text);

                    // A CRLF spanning the edit boundary is a single line ending.
                    // Scanning the inserted text alone would count both halves.
                    let joins_crlf = |at: usize| {
                        self.content[..at].ends_with('\r') && self.content[at..].starts_with('\n')
                    };
                    let at = start_offset as usize;
                    if joins_crlf(at) || joins_crlf(at + text.len()) {
                        self.line_offsets = computed_line_offsets(&self.content, true, None);
                        continue;
                    }

                    let (start_line, end_line) = (start.line, end.line);
                    assert!(start_line <= end_line);
                    let added_line_offsets = computed_line_offsets(text, false, Some(start_offset));
                    let num_added_line_offsets = added_line_offsets.len();

                    let splice_start = start_line as usize + 1;
                    let splice_end = std::cmp::min(end_line, self.line_count() - 1) as usize;
                    self.line_offsets
                        .splice(splice_start..=splice_end, added_line_offsets);

                    let diff =
                        (text.len() as i32).saturating_sub_unsigned(end_offset - start_offset);
                    if diff != 0 {
                        for i in
                            (splice_start + num_added_line_offsets)..(self.line_count() as usize)
                        {
                            self.line_offsets[i] = self.line_offsets[i].saturating_add_signed(diff);
                        }
                    }
                }
                None => {
                    // Full Text
                    // update line_offsets
                    self.line_offsets = computed_line_offsets(text, true, None);

                    // update content
                    self.content = text.to_owned();
                }
            }
        }

        self.version = version;
    }

    /// As demonstrated by test_multiple_position_same_offset(), in some cases,
    /// there are multiple ways to reference the same Position. We map to a
    /// "canonical Position" so we can avoid worrying about edge cases all over
    /// the place.
    fn find_canonical_position(&self, position: &Position) -> (Position, u32) {
        let offset = self.offset_at(*position);
        if offset == 0 {
            (
                Position {
                    line: 0,
                    character: 0,
                },
                0,
            )
        } else if position.line >= self.line_count() {
            // Clamp out-of-range lines to the canonical end-of-document position.
            (self.position_at(offset), offset)
        } else if matches!(
            self.content.as_bytes().get(offset as usize - 1),
            Some(b'\n' | b'\r')
        ) {
            if self.line_offsets.get(position.line as usize) == Some(&offset) {
                (*position, offset)
            } else if self.line_offsets.get(position.line as usize + 1) == Some(&offset) {
                (
                    Position {
                        line: position.line + 1,
                        character: 0,
                    },
                    offset,
                )
            } else {
                panic!(
                    "Could not determine canonical value for {position:?} in {:?}",
                    self.content
                )
            }
        } else {
            (*position, offset)
        }
    }

    /// Document's language id
    pub fn language_id(&self) -> &str {
        &self.language_id
    }

    /// Returns the position encoding kind used by this document when
    /// converting between LSP positions and byte offsets.
    pub fn encoding(&self) -> PositionEncodingKind {
        self.encoding.clone()
    }

    /// Document's version
    pub fn version(&self) -> i32 {
        self.version
    }

    /// Get document content
    ///
    /// # Examples
    ///
    /// Basic usage:
    /// ```
    /// use lsp_textdocument::FullTextDocument;
    /// use lsp_types::{Range, Position};
    ///
    /// let text_documents = FullTextDocument::new("plain_text".to_string(), 1, "hello rust!".to_string());
    ///
    /// // get document all content
    /// let content = text_documents.get_content(None);
    /// assert_eq!(content, "hello rust!");
    ///
    /// // get document specify content by range
    /// let (start, end) = (Position::new(0, 1), Position::new(0, 9));
    /// let range = Range::new(start, end);
    /// let sub_content = text_documents.get_content(Some(range));
    /// assert_eq!(sub_content, "ello rus");
    /// ```
    pub fn get_content(&self, range: Option<Range>) -> &str {
        match range {
            Some(Range { start, end }) => {
                let start = self.offset_at(start);
                let end = self.offset_at(end).min(self.content_len());
                self.content.get(start as usize..end as usize).unwrap()
            }
            None => &self.content,
        }
    }

    fn get_line_and_offset(&self, line: u32) -> Option<(&str, u32)> {
        self.line_offsets.get(line as usize).map(|&line_offset| {
            let len: u32 = self.content_len();
            let eol_offset = self.line_offsets.get((line + 1) as usize).unwrap_or(&len);
            let line = &self.content[line_offset as usize..*eol_offset as usize];
            (strip_line_ending(line), line_offset)
        })
    }

    fn get_line(&self, line: u32) -> Option<&str> {
        self.get_line_and_offset(line).map(|(line, _)| line)
    }

    /// A amount of document content line
    pub fn line_count(&self) -> u32 {
        self.line_offsets
            .len()
            .try_into()
            .expect("The number of lines of text passed in is too long")
    }

    /// The length of the document content in UTF-8 bytes
    pub fn content_len(&self) -> u32 {
        self.content
            .len()
            .try_into()
            .expect("The length of the text passed in is too long")
    }

    /// Converts a zero-based byte offset in the UTF8-encoded content to a position
    ///
    /// the offset is in bytes, the position is in UTF16 code units. rounds down if
    /// the offset is not on a code unit boundary, or is beyond the end of the
    /// content.
    pub fn position_at(&self, offset: u32) -> Position {
        let offset = offset.min(self.content_len());
        let line_count = self.line_count();
        if line_count == 1 {
            // only one line
            return Position {
                line: 0,
                character: bytes_to_units(self.get_line(0).unwrap(), offset, &self.encoding),
            };
        }

        let (mut low, mut high) = (0, line_count);
        while low < high {
            let mid = (low + high) / 2;
            if offset
                >= *self
                    .line_offsets
                    .get(mid as usize)
                    .expect("Unknown mid value")
            {
                low = mid + 1;
            } else {
                high = mid;
            }
        }

        if low == 0 {
            // offset is on the first line
            return Position {
                line: 0,
                character: bytes_to_units(self.get_line(0).unwrap(), offset, &self.encoding),
            };
        }

        let line = low - 1;

        Position {
            line,
            character: bytes_to_units(
                self.get_line(line).unwrap(),
                offset - self.line_offsets[line as usize],
                &self.encoding,
            ),
        }
    }

    /// Converts a position to a zero-based byte offset, suitable for slicing the
    /// UTF-8 encoded content.
    pub fn offset_at(&self, position: Position) -> u32 {
        let Position { line, character } = position;
        match self.get_line_and_offset(line) {
            Some((line, offset)) => {
                offset + units_to_bytes(line, character, &self.encoding)
            }
            None => {
                if line >= self.line_count() {
                    self.content_len()
                } else {
                    0
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lsp_types::PositionEncodingKind;

    fn full_text_document() -> FullTextDocument {
        FullTextDocument::new(
            "js".to_string(),
            2,
            "he\nllo\nworld\r\nfoo\rbar".to_string(),
        )
    }

    #[test]
    fn test_offset_at() {
        let text_document = full_text_document();

        let offset = text_document.offset_at(Position {
            line: 1,
            character: 1,
        });
        assert_eq!(offset, 4);

        let offset = text_document.offset_at(Position {
            line: 2,
            character: 3,
        });
        assert_eq!(offset, 10);

        // the `f` in `foo` (\r\n is a single line terminator)
        let offset = text_document.offset_at(Position {
            line: 3,
            character: 1,
        });
        assert_eq!(offset, 15);
    }

    /// basic multilingual plane
    #[test]
    fn test_offset_at_bmp() {
        // Euro symbol
        let text_document = FullTextDocument::new("js".to_string(), 2, "\u{20AC} euro".to_string());

        let offset = text_document.offset_at(Position {
            line: 0,
            // E euro
            //   ^
            character: 2,
        });
        assert_eq!(offset, 4);
    }

    /// supplementary multilingual plane, aka surrogate pair
    #[test]
    fn test_offset_at_smp() {
        // Deseret Small Letter Yee
        let text_document = FullTextDocument::new("js".to_string(), 2, "\u{10437} yee".to_string());
        let offset = text_document.offset_at(Position {
            line: 0,
            // HL yee
            //    ^
            character: 3,
        });
        assert_eq!(offset, 5);
    }

    /// a character beyond the end of the line should clamp to the end of the line
    #[test]
    fn test_offset_at_beyond_end_of_line() {
        let text_document =
            FullTextDocument::new("js".to_string(), 2, "\u{20AC} abc\nline 2".to_string());
        // "\u{20AC} abc\nline 2" in UTF-8:
        // \xE2 \x82 \xAC \x20 \x61 \x62 \x63 \x0A \x6C \x69 \x6E \x65 \x20 \x32
        // ^ line 1 == 0                           ^ line 2 == 8
        assert_eq!(text_document.line_offsets, vec![0, 8]);

        let offset = text_document.offset_at(Position {
            line: 0,
            character: 100,
        });
        assert_eq!(offset, 7);
    }

    #[test]
    fn test_utf8_encoding_positions() {
        let text_document = FullTextDocument::new_with_encoding(
            "plain".to_string(),
            1,
            "\u{1F496}abc".to_string(),
            PositionEncodingKind::UTF8,
        );

        // UTF-8 character offset is in bytes; emoji is 4 bytes.
        assert_eq!(
            text_document.offset_at(Position {
                line: 0,
                character: 4,
            }),
            4
        );
        assert_eq!(
            text_document.position_at(4),
            Position {
                line: 0,
                character: 4,
            }
        );

        // beyond line end clamps to line end
        assert_eq!(
            text_document.offset_at(Position {
                line: 0,
                character: 99,
            }),
            text_document.content_len()
        );
    }

    #[test]
    fn test_utf32_encoding_positions() {
        let text_document = FullTextDocument::new_with_encoding(
            "plain".to_string(),
            1,
            "\u{1F496}abc".to_string(),
            PositionEncodingKind::UTF32,
        );

        // UTF-32 character offset is in Unicode scalars; emoji counts as 1.
        assert_eq!(
            text_document.offset_at(Position {
                line: 0,
                character: 1,
            }),
            4
        );
        assert_eq!(
            text_document.position_at(4),
            Position {
                line: 0,
                character: 1,
            }
        );

        // Position after the emoji should move into ASCII bytes/scalars correctly.
        assert_eq!(
            text_document.offset_at(Position {
                line: 0,
                character: 3,
            }),
            6
        );
        assert_eq!(
            text_document.position_at(6),
            Position {
                line: 0,
                character: 3,
            }
        );
    }

    #[test]
    fn test_position_at() {
        let text_document = full_text_document();

        let position = text_document.position_at(5);
        assert_eq!(
            position,
            Position {
                line: 1,
                character: 2
            }
        );

        let position = text_document.position_at(11);
        assert_eq!(
            position,
            Position {
                line: 2,
                character: 4,
            }
        );

        let position = text_document.position_at(15);
        assert_eq!(
            position,
            Position {
                line: 3,
                character: 1,
            }
        );

        let position = text_document.position_at(0);
        assert_eq!(
            position,
            Position {
                line: 0,
                character: 0,
            }
        );
    }

    /// basic multilingual plane
    #[test]
    fn test_position_at_bmp() {
        // Euro symbol
        let text_document = FullTextDocument::new("js".to_string(), 2, "\u{20AC} euro".to_string());
        let position = text_document.position_at(4);
        assert_eq!(
            position,
            Position {
                line: 0,
                // E euro
                //   ^
                character: 2,
            }
        );

        // multi-line content
        let text_document =
            FullTextDocument::new("js".to_string(), 2, "\n\n\u{20AC} euro\n\n".to_string());
        let position = text_document.position_at(6);
        assert_eq!(
            position,
            Position {
                line: 2,
                // E euro
                //   ^
                character: 2,
            }
        );
    }

    /// supplementary multilingual plane, aka surrogate pair
    #[test]
    fn test_position_at_smp() {
        // Deseret Small Letter Yee
        let text_document = FullTextDocument::new("js".to_string(), 2, "\u{10437} yee".to_string());
        assert_eq!(
            text_document.position_at(5),
            Position {
                line: 0,
                // HL yee
                //    ^
                character: 3,
            }
        );

        // \u{10437} is 4 bytes wide. if not on a char boundary, round down
        assert_eq!(
            text_document.position_at(2),
            Position {
                line: 0,
                character: 0,
            }
        );

        // multi-line content
        let text_document =
            FullTextDocument::new("js".to_string(), 2, "\n\n\u{10437} yee\n\n".to_string());
        let position = text_document.position_at(7);
        assert_eq!(
            position,
            Position {
                line: 2,
                // HL yee
                //    ^
                character: 3,
            }
        );
    }

    /// https://github.com/GiveMe-A-Name/lsp-textdocument/issues/53
    #[test]
    fn test_position_at_line_head() {
        let text_document = FullTextDocument::new("js".to_string(), 2, "\nyee\n\n".to_string());
        let position = text_document.position_at(1);
        assert_eq!(
            position,
            Position {
                line: 1,
                character: 0,
            }
        );
    }

    #[test]
    fn test_get_content() {
        let text_document = full_text_document();

        let start = Position {
            line: 0,
            character: 0,
        };
        let end = Position {
            line: 1,
            character: 2,
        };
        let range = Range { start, end };
        let content = text_document.get_content(Some(range));
        assert_eq!(content, "he\nll");

        let end = Position {
            line: 100,
            character: 100,
        };
        let range = Range { start, end };
        let content = text_document.get_content(Some(range));
        assert_eq!(content, text_document.content);

        let range = Range {
            start: Position {
                line: 1,
                character: 0,
            },
            end: Position {
                line: 2,
                character: 3,
            },
        };
        let content = text_document.get_content(Some(range));
        assert_eq!(content, "llo\nwor");
    }

    /// basic multilingual plane
    #[test]
    fn test_get_content_bmp() {
        // Euro symbol
        let text_document = FullTextDocument::new("js".to_string(), 2, "\u{20AC} euro".to_string());

        // Euro symbol is 1 UTF16 code unit wide
        let range = Range {
            start: Position {
                line: 0,
                character: 0,
            },
            end: Position {
                line: 0,
                character: 1,
            },
        };
        let content = text_document.get_content(Some(range));
        assert_eq!(content, "\u{20AC}");

        // E euro
        //   ^
        let range = Range {
            start: Position {
                line: 0,
                character: 2,
            },
            end: Position {
                line: 0,
                character: 3,
            },
        };
        let content = text_document.get_content(Some(range));
        assert_eq!(content, "e");
    }

    /// supplementary multilingual plane, aka surrogate pairs
    #[test]
    fn test_get_content_smp() {
        // Deseret Small Letter Yee
        let text_document = FullTextDocument::new("js".to_string(), 2, "\u{10437} yee".to_string());

        // surrogate pairs are 2 UTF16 code units wide
        let range = Range {
            start: Position {
                line: 0,
                character: 0,
            },
            end: Position {
                line: 0,
                character: 2,
            },
        };
        let content = text_document.get_content(Some(range));
        assert_eq!(content, "\u{10437}");
    }

    #[test]
    fn test_update_full_content() {
        let mut text_document = full_text_document();
        let new_text = "hello\n js!";

        text_document.update(
            &[TextDocumentContentChangeEvent {
                text: new_text.to_string(),
                range: None,
                range_length: None,
            }],
            1,
        );

        assert_eq!(&text_document.content, new_text);
        assert_eq!(text_document.line_offsets, vec![0, 6]);
    }

    #[test]
    fn test_update_joins_crlf() {
        for (original, start, end, replacement) in [
            ("a\rb", Position::new(1, 0), Position::new(1, 0), "\n"),
            ("a\nb", Position::new(0, 1), Position::new(0, 1), "\r"),
            ("a\rX\nb", Position::new(1, 0), Position::new(1, 1), ""),
        ] {
            let mut doc = FullTextDocument::new("js".into(), 1, original.into());
            doc.update(
                &[TextDocumentContentChangeEvent {
                    range: Some(Range::new(start, end)),
                    range_length: None,
                    text: replacement.into(),
                }],
                2,
            );
            assert_eq!(doc.content, "a\r\nb");
            assert_eq!(doc.line_offsets, vec![0, 3]);
            assert_eq!(doc.offset_at(Position::new(1, 0)), 3);
            assert_eq!(doc.position_at(3), Position::new(1, 0));
            assert_eq!(doc.version(), 2);
        }
    }

    #[test]
    fn test_update_part_content() {
        let mut text_document = full_text_document();
        assert_eq!(text_document.version(), 2);
        let new_text = String::from("xx\ny");
        let range = Range {
            start: Position {
                line: 1,
                character: 0,
            },
            end: Position {
                line: 1,
                character: 3,
            },
        };
        text_document.update(
            &[TextDocumentContentChangeEvent {
                range: Some(range),
                range_length: None,
                text: new_text,
            }],
            1,
        );

        assert_eq!(&text_document.content, "he\nxx\ny\nworld\r\nfoo\rbar");
        assert_eq!(text_document.line_offsets, vec![0, 3, 6, 8, 15, 19]);
        assert_eq!(text_document.version(), 1)
    }

    #[test]
    fn test_update_new_content_at_end() {
        let mut text_document = full_text_document();
        let new_text = String::from("bar\nbaz");

        let range = Range {
            start: Position {
                line: 4,
                character: 0,
            },
            end: Position {
                line: 5,
                character: 0,
            },
        };
        text_document.update(
            &[TextDocumentContentChangeEvent {
                range: Some(range),
                range_length: None,
                text: new_text,
            }],
            1,
        );

        assert_eq!(&text_document.content, "he\nllo\nworld\r\nfoo\rbar\nbaz");
        assert_eq!(text_document.line_offsets, vec![0, 3, 7, 14, 18, 22]);
    }

    #[test]
    #[should_panic(
        expected = "Start offset must be less than end offset. 2:0 (offset 7) is not <= 1:0 (offset 3)"
    )]
    fn test_update_invalid_range() {
        let mut text_document = full_text_document();
        // start is after end
        let range = Range {
            start: Position {
                line: 2,
                character: 0,
            },
            end: Position {
                line: 1,
                character: 0,
            },
        };
        text_document.update(
            &[TextDocumentContentChangeEvent {
                text: String::from(""),
                range: Some(range),
                range_length: Some(0),
            }],
            1,
        );
    }

    /// Positions at or beyond the end of a line clamp to the same offset before
    /// the line ending, distinct from the start of the following line.
    #[test]
    fn test_multiple_position_same_offset() {
        let text_document = full_text_document();
        let end_of_first_line = Position {
            line: 0,
            character: 2,
        };
        let past_end_of_first_line = Position {
            line: 0,
            character: 3,
        };
        let beyond_end_of_first_line = Position {
            line: 0,
            character: 10_000,
        };
        let start_of_second_line = Position {
            line: 1,
            character: 0,
        };

        assert_eq!(text_document.offset_at(end_of_first_line), 2);
        assert_eq!(text_document.offset_at(past_end_of_first_line), 2);
        assert_eq!(text_document.offset_at(beyond_end_of_first_line), 2);
        assert_eq!(text_document.offset_at(start_of_second_line), 3);
    }

    #[test]
    fn test_insert_using_positions_after_newline_at_end_of_line() {
        let mut doc = FullTextDocument::new(
            "text".to_string(),
            0,
            "0:1332533\n0:1332534\n0:1332535\n0:1332536\n".to_string(),
        );
        doc.update(
            &[TextDocumentContentChangeEvent {
                range: Some(Range {
                    // Start of line 2 (after \n at the end of line 1).
                    start: Position {
                        line: 2,
                        character: 0,
                    },
                    // Start of line 3 (after \n at the end of line 2).
                    end: Position {
                        line: 3,
                        character: 0,
                    },
                }),
                range_length: None,
                text: "1:6188912\n1:6188913\n1:6188914\n".to_string(),
            }],
            1,
        );
        assert_eq!(
            doc.get_content(None),
            concat!(
                "0:1332533\n0:1332534\n",
                "1:6188912\n1:6188913\n1:6188914\n",
                "0:1332536\n",
            ),
        );
        assert_eq!(doc.line_offsets, vec!(0, 10, 20, 30, 40, 50, 60));
    }

    #[test]
    fn test_insert_using_clamped_positions_past_end_of_line() {
        let mut doc = FullTextDocument::new(
            "text".to_string(),
            0,
            "0:1332533\n0:1332534\n0:1332535\n0:1332536\n".to_string(),
        );
        doc.update(
            &[TextDocumentContentChangeEvent {
                range: Some(Range {
                    // Clamps before \n at the end of line 1.
                    start: Position {
                        line: 1,
                        character: 10,
                    },
                    // Clamps before \n at the end of line 2.
                    end: Position {
                        line: 2,
                        character: 10,
                    },
                }),
                range_length: None,
                text: "1:6188912\n1:6188913\n1:6188914\n".to_string(),
            }],
            1,
        );
        assert_eq!(
            doc.get_content(None),
            "0:1332533\n0:13325341:6188912\n1:6188913\n1:6188914\n\n0:1332536\n",
        );
        assert_eq!(doc.line_offsets, vec![0, 10, 29, 39, 49, 50, 60]);
        assert_positions_match_fresh(&doc);
    }

    #[test]
    fn test_line_offsets() {
        let mut doc =
            FullTextDocument::new("text".to_string(), 0, "123456789\n123456789\n".to_string());
        assert_eq!(doc.line_offsets, vec!(0, 10, 20));
        doc.update(
            &[TextDocumentContentChangeEvent {
                range: Some(Range {
                    start: Position {
                        line: 1,
                        character: 5,
                    },
                    end: Position {
                        line: 1,
                        character: 5,
                    },
                }),
                range_length: None,
                text: "\nA\nB\nC\n".to_string(),
            }],
            1,
        );
        assert_eq!(doc.get_content(None), "123456789\n12345\nA\nB\nC\n6789\n",);
        assert_eq!(doc.line_offsets, vec!(0, 10, 16, 18, 20, 22, 27));
    }

    /// This tests a regression caused by confusing byte and character offsets.
    /// When [update] was called on a position whose offset points just after a
    /// non-newline when interpreted as bytes, but pointed just after at a
    /// newline when interpreted as chars, it led to a crash.
    #[test]
    fn test_find_canonical_position_regression() {
        // \u{20AC} is a single character in utf-16 but 3 bytes in utf-8,
        // so the offsets in bytes of everything after it is +2 their offsets
        // in characters.
        let str = "\u{20AC}456789\n123456789\n";
        let mut doc = FullTextDocument::new("text".to_string(), 0, str.to_string());

        let pos = Position {
            line: 0,
            character: 6,
        };
        let offset = doc.offset_at(pos) as usize;
        assert_ne!(str.as_bytes().get(offset - 1), Some(&b'\n'));
        assert_eq!(str.chars().nth(offset - 1), Some('\n'));

        doc.update(
            &[TextDocumentContentChangeEvent {
                range: Some(Range {
                    start: pos,
                    end: Position {
                        line: 0,
                        character: 7,
                    },
                }),
                range_length: None,
                text: "X".to_string(),
            }],
            1,
        );
        assert_eq!(doc.get_content(None), "\u{20AC}45678X\n123456789\n",);
        assert_eq!(doc.line_offsets, vec!(0, 10, 20));
    }

    fn assert_positions_match_fresh(doc: &FullTextDocument) {
        let fresh = FullTextDocument::new_with_encoding(
            doc.language_id().to_string(),
            doc.version(),
            doc.get_content(None).to_string(),
            doc.encoding(),
        );
        assert_eq!(doc.line_offsets, fresh.line_offsets);
        for offset in 0..=doc.content_len() {
            assert_eq!(
                doc.position_at(offset),
                fresh.position_at(offset),
                "position_at({offset}) mismatch for {:?}",
                doc.get_content(None)
            );
        }
        for line in 0..=doc.line_count() {
            for character in [0, 1, 2, 3, 4, 5, 100] {
                let pos = Position::new(line, character);
                assert_eq!(
                    doc.offset_at(pos),
                    fresh.offset_at(pos),
                    "offset_at({pos:?}) mismatch for {:?}",
                    doc.get_content(None)
                );
            }
        }
    }

    #[test]
    fn test_edit_past_end_of_crlf_line() {
        let mut doc = FullTextDocument::new("text".to_string(), 1, "a\r\nb".to_string());
        doc.update(
            &[TextDocumentContentChangeEvent {
                range: Some(Range::new(Position::new(0, 2), Position::new(0, 2))),
                range_length: None,
                text: "x".to_string(),
            }],
            2,
        );
        assert_eq!(doc.get_content(None), "ax\r\nb");
        assert_eq!(doc.line_offsets, vec![0, 4]);
        assert_eq!(doc.offset_at(Position::new(0, 2)), 2);
        assert_positions_match_fresh(&doc);
    }

    #[test]
    fn test_edit_past_end_of_lone_cr_line() {
        let mut doc = FullTextDocument::new("text".to_string(), 1, "a\rb".to_string());
        doc.update(
            &[TextDocumentContentChangeEvent {
                range: Some(Range::new(Position::new(0, 2), Position::new(0, 2))),
                range_length: None,
                text: "x".to_string(),
            }],
            2,
        );
        assert_eq!(doc.get_content(None), "ax\rb");
        assert_eq!(doc.line_offsets, vec![0, 3]);
        assert_positions_match_fresh(&doc);
    }

    #[test]
    fn test_line_ending_positions_across_encodings() {
        // (text, line0_bytes, eol_bytes, utf8_units, utf16_units, utf32_units)
        let cases = [
            ("a\r\nb", 1u32, 2u32, 1u32, 1u32, 1u32),
            ("a\nb", 1, 1, 1, 1, 1),
            ("a\rb", 1, 1, 1, 1, 1),
            ("\r\n", 0, 2, 0, 0, 0),
            ("\n", 0, 1, 0, 0, 0),
            ("\r", 0, 1, 0, 0, 0),
            ("\u{20AC}\r\nb", 3, 2, 3, 1, 1),
            ("\u{1F496}\r\nb", 4, 2, 4, 2, 1),
        ];

        for encoding in [
            PositionEncodingKind::UTF8,
            PositionEncodingKind::UTF16,
            PositionEncodingKind::UTF32,
        ] {
            for (text, line0_bytes, eol_bytes, utf8_units, utf16_units, utf32_units) in cases {
                let doc = FullTextDocument::new_with_encoding(
                    "text".to_string(),
                    1,
                    text.to_string(),
                    encoding.clone(),
                );
                let line0_units = if encoding == PositionEncodingKind::UTF8 {
                    utf8_units
                } else if encoding == PositionEncodingKind::UTF16 {
                    utf16_units
                } else {
                    utf32_units
                };

                // Positions at or past line 0 content clamp before the line terminator.
                for extra in [0, 1, 2, 100] {
                    assert_eq!(
                        doc.offset_at(Position::new(0, line0_units + extra)),
                        line0_bytes,
                        "encoding={encoding:?}, text={text:?}, extra={extra}"
                    );
                }

                // Next line starts immediately after the line terminator.
                let next_line_offset = line0_bytes + eol_bytes;
                assert_eq!(doc.offset_at(Position::new(1, 0)), next_line_offset);
                assert_eq!(doc.position_at(next_line_offset), Position::new(1, 0));

                // Offsets at the line ending (including between \r and \n) clamp to line 0 end.
                assert_eq!(
                    doc.position_at(line0_bytes),
                    Position::new(0, line0_units),
                    "encoding={encoding:?}, text={text:?}"
                );
                if eol_bytes == 2 {
                    assert_eq!(
                        doc.position_at(line0_bytes + 1),
                        Position::new(0, line0_units),
                        "offset inside CRLF did not clamp: encoding={encoding:?}, text={text:?}"
                    );
                }
            }
        }

        // Surrogate pair rounding in UTF-16 alongside CRLF.
        let emoji_utf16 = FullTextDocument::new_with_encoding(
            "text".to_string(),
            1,
            "\u{1F496}\r\nb".to_string(),
            PositionEncodingKind::UTF16,
        );
        assert_eq!(emoji_utf16.offset_at(Position::new(0, 1)), 0);
        assert_eq!(emoji_utf16.position_at(2), Position::new(0, 0));
        assert_eq!(emoji_utf16.position_at(4), Position::new(0, 2));
        assert_eq!(emoji_utf16.position_at(5), Position::new(0, 2));
        assert_eq!(emoji_utf16.position_at(6), Position::new(1, 0));
    }

    #[test]
    fn test_update_out_of_range_line() {
        for original in ["a\n", "a\r", "a\r\n", "a\nb", "a\rb"] {
            for (extra_lines, inserted) in [(0u32, "x"), (5u32, "x\ny")] {
                let mut doc = FullTextDocument::new("text".to_string(), 1, original.to_string());
                let out_of_range = Position::new(doc.line_count() + extra_lines, 10);
                doc.update(
                    &[TextDocumentContentChangeEvent {
                        range: Some(Range::new(out_of_range, out_of_range)),
                        range_length: None,
                        text: inserted.to_string(),
                    }],
                    2,
                );
                assert_eq!(doc.get_content(None), format!("{original}{inserted}"));
                assert_positions_match_fresh(&doc);
            }

            // Replacing from a valid start to an out-of-range end line should not panic.
            let mut doc = FullTextDocument::new("text".to_string(), 1, original.to_string());
            let end = Position::new(doc.line_count() + 2, 0);
            doc.update(
                &[TextDocumentContentChangeEvent {
                    range: Some(Range::new(Position::new(0, 0), end)),
                    range_length: None,
                    text: "z".to_string(),
                }],
                2,
            );
            assert_eq!(doc.get_content(None), "z");
            assert_positions_match_fresh(&doc);
        }
    }

    #[test]
    fn test_edit_at_start_of_line_after_lone_cr() {
        let mut doc = FullTextDocument::new("text".to_string(), 1, "a\rb".to_string());
        doc.update(
            &[TextDocumentContentChangeEvent {
                range: Some(Range::new(Position::new(1, 0), Position::new(1, 0))),
                range_length: None,
                text: "x".to_string(),
            }],
            2,
        );
        assert_eq!(doc.get_content(None), "a\rxb");
        assert_eq!(doc.line_offsets, vec![0, 2]);
        assert_positions_match_fresh(&doc);

        doc.update(
            &[TextDocumentContentChangeEvent {
                range: Some(Range::new(Position::new(1, 0), Position::new(1, 1))),
                range_length: None,
                text: "yz".to_string(),
            }],
            3,
        );
        assert_eq!(doc.get_content(None), "a\ryzb");
        assert_eq!(doc.line_offsets, vec![0, 2]);
        assert_positions_match_fresh(&doc);
    }

    #[test]
    fn test_update_joins_crlf_edge_cases() {
        let cases = [
            // Deleting characters between \r and \n joins them into a single CRLF.
            (
                "a\rXY\nb",
                Position::new(1, 0),
                Position::new(1, 2),
                "",
                "a\r\nb",
                vec![0, 3],
            ),
            // Inserting \r before \r\n creates a lone \r followed by \r\n.
            (
                "a\r\nb",
                Position::new(0, 1),
                Position::new(0, 1),
                "\r",
                "a\r\r\nb",
                vec![0, 2, 4],
            ),
            // Inserting \n before \r\n keeps both terminators separate.
            (
                "a\r\nb",
                Position::new(0, 1),
                Position::new(0, 1),
                "\n",
                "a\n\r\nb",
                vec![0, 2, 4],
            ),
            // Multi-line deletion bringing \r and \n together.
            (
                "a\rX\nY\nb",
                Position::new(1, 0),
                Position::new(2, 1),
                "",
                "a\r\nb",
                vec![0, 3],
            ),
            // Multi-line replacement ending with \r right before an existing \n.
            (
                "a\rfoo\nbar",
                Position::new(0, 1),
                Position::new(1, 3),
                "\r",
                "a\r\nbar",
                vec![0, 3],
            ),
        ];

        for (original, start, end, replacement, expected_content, expected_offsets) in cases {
            let mut doc = FullTextDocument::new("text".to_string(), 1, original.to_string());
            doc.update(
                &[TextDocumentContentChangeEvent {
                    range: Some(Range::new(start, end)),
                    range_length: None,
                    text: replacement.to_string(),
                }],
                2,
            );
            assert_eq!(doc.get_content(None), expected_content);
            assert_eq!(doc.line_offsets, expected_offsets);
            assert_positions_match_fresh(&doc);
        }
    }
}
