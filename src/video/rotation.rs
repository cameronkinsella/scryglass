//! The display rotation a container stores beside its encoded frames.

use ffmpeg::codec::packet::side_data;
use ffmpeg_next as ffmpeg;

/// Quarter turns clockwise that bring the stream's frames upright, 0 when the
/// container stores no display matrix.
pub(super) fn stream_rotation(stream: &ffmpeg::Stream<'_>) -> u8 {
    stream
        .side_data()
        .find(|data| data.kind() == side_data::Type::DisplayMatrix)
        .and_then(|data| parse_matrix(data.data()))
        .map_or(0, |matrix| quarter_turns(&matrix))
}

/// Read the 3x3 native-endian matrix out of its side-data bytes.
fn parse_matrix(bytes: &[u8]) -> Option<[i32; 9]> {
    let (words, _) = bytes.as_chunks::<4>();
    let mut matrix = [0; 9];
    for (value, word) in matrix.iter_mut().zip(words.get(..9)?) {
        *value = i32::from_ne_bytes(*word);
    }
    Some(matrix)
}

/// Clockwise quarter turns for a display matrix, rounded to the nearest.
/// Mirroring is dropped, leaving the image upright. A singular matrix has no
/// angle and reads as unrotated.
fn quarter_turns(matrix: &[i32; 9]) -> u8 {
    let mut matrix = *matrix;
    let [a, b, _, c, d, ..] = matrix.map(i64::from);
    // A mirrored matrix has a negative determinant. Undo a horizontal flip, or
    // the flip itself would read as a half turn.
    if a * d - b * c < 0 {
        matrix[0] = matrix[0].saturating_neg();
        matrix[3] = matrix[3].saturating_neg();
    }
    // SAFETY: the function reads nine i32 values, which the array holds.
    let counterclockwise = unsafe { ffmpeg::ffi::av_display_rotation_get(matrix.as_ptr()) };
    if !counterclockwise.is_finite() {
        return 0;
    }
    (-counterclockwise / 90.0).round().rem_euclid(4.0) as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    const ONE: i32 = 1 << 16;

    fn matrix(a: i32, b: i32, c: i32, d: i32) -> [i32; 9] {
        [a, b, 0, c, d, 0, 0, 0, 1 << 30]
    }

    #[test]
    fn each_quarter_turn_reads_clockwise() {
        assert_eq!(quarter_turns(&matrix(ONE, 0, 0, ONE)), 0);
        assert_eq!(quarter_turns(&matrix(0, ONE, -ONE, 0)), 1);
        assert_eq!(quarter_turns(&matrix(-ONE, 0, 0, -ONE)), 2);
        assert_eq!(quarter_turns(&matrix(0, -ONE, ONE, 0)), 3);
    }

    #[test]
    fn a_slight_tilt_rounds_to_the_nearest_turn() {
        assert_eq!(quarter_turns(&matrix(ONE, 1000, -1000, ONE)), 0);
        assert_eq!(quarter_turns(&matrix(ONE, -1000, 1000, ONE)), 0);
        assert_eq!(quarter_turns(&matrix(1000, ONE, -ONE, 1000)), 1);
    }

    #[test]
    fn mirroring_does_not_read_as_a_turn() {
        assert_eq!(quarter_turns(&matrix(-ONE, 0, 0, ONE)), 0);
        // A vertical flip is a horizontal one plus a half turn.
        assert_eq!(quarter_turns(&matrix(ONE, 0, 0, -ONE)), 2);
        // A quarter turn, then a horizontal flip.
        assert_eq!(quarter_turns(&matrix(0, ONE, ONE, 0)), 1);
        assert_eq!(quarter_turns(&matrix(0, -ONE, -ONE, 0)), 3);
    }

    #[test]
    fn a_singular_matrix_is_unrotated() {
        assert_eq!(quarter_turns(&[0; 9]), 0);
    }

    #[test]
    fn parses_side_data_bytes_and_rejects_short_ones() {
        let expected = matrix(0, ONE, -ONE, 0);
        let bytes: Vec<u8> = expected.iter().flat_map(|v| v.to_ne_bytes()).collect();
        assert_eq!(parse_matrix(&bytes), Some(expected));
        assert_eq!(parse_matrix(&bytes[..35]), None);
    }
}
