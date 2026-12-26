//! Reads what stands on each square of a board in a picture: nothing, a white piece or a
//! black one.
//!
//! Comparing how squares look before and after a move misses changes: a site's highlight
//! can cancel out the piece that arrived. What stands on a square does not depend on its
//! highlight, and with the position known it is enough to tell every legal move apart: a
//! move empties the square it leaves and puts its colour on the one it goes to.

use crate::board_finder::{BoardBox, Picture};
use crate::board_watch::squares_of;
use crate::notation;
use cozy_chess::{Board, Color, Move, Piece, Square};

/// What stands on each square, as far as a picture tells.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reading {
    /// By square index, a1 first, h8 last.
    squares: Vec<Option<Color>>,
}

/// What a reading says about a move and its reply.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MoveReading {
    /// The board is as before the move: it was not made.
    NotMade,
    /// The move is on the board, and no reply yet.
    Made,
    /// The move and this reply are on the board.
    Replied(Move),
    /// The board shows neither: a piece on its way, or something over the board.
    Unclear,
}

/// Samples taken across and down the part of a square where a piece stands.
const SAMPLES: usize = 16;
/// Where that part starts and ends, as shares of the square.
const PIECE_SPAN: (f64, f64) = (0.14, 0.86);
/// How far inside the square's edge its own colour is sampled, as a share of the square.
const RING_INSET: f64 = 0.06;
/// Samples along each side of that ring.
const RING_SAMPLES: usize = 8;
/// Two samples this close, summed over channels, are the same colour.
const SAME_COLOUR: u32 = 36;
/// Pieces are grey, from black to white: their channels are at most this far apart, while
/// highlights, move dots and arrows are coloured.
const MAX_TINT: u8 = 26;
/// A grey this bright belongs to a white piece.
const WHITE_FROM: u8 = 190;
/// A grey this dark belongs to a black piece, or to a white one's outline.
const BLACK_TO: u8 = 115;
/// The least share of samples a piece covers.
const MIN_PIECE_SHARE: f64 = 0.15;
/// A piece is white when at least this share of its samples is bright: white pieces have
/// dark outlines, and black ones thin bright lines. On lichess's pieces the white queen has
/// the least, 0.46, and the black king the most of the black ones, 0.26.
const MIN_WHITE_SHARE: f64 = 0.36;

/// Reads the board at `board` in `picture`, seen from black's side when `is_flipped`.
/// `None` when the board is not wholly in the picture.
pub fn read(picture: &Picture<'_>, board: &BoardBox, is_flipped: bool) -> Option<Reading> {
    if !picture.fits() {
        return None;
    }
    let side = board.size / 8.0;
    let squares = (0..64)
        .map(|index| piece_colour(picture, corner_of(index, board, is_flipped), side))
        .collect::<Option<Vec<_>>>()?;
    Some(Reading { squares })
}

/// The colour of the piece on the square at `corner`, if one stands there. The outer
/// `None` is for a square that is not in the picture.
fn piece_colour(picture: &Picture<'_>, corner: (f64, f64), side: f64) -> Option<Option<Color>> {
    let own_colour = square_colour(picture, corner, side)?;
    let (mut bright, mut dark) = (0u32, 0u32);
    for colour in piece_samples(picture, corner, side)? {
        let least = colour.into_iter().min().unwrap_or_default();
        let most = colour.into_iter().max().unwrap_or_default();
        if most - least > MAX_TINT || difference(colour, own_colour) <= SAME_COLOUR {
            continue;
        }
        if least >= WHITE_FROM {
            bright += 1;
        } else if most <= BLACK_TO {
            dark += 1;
        }
    }
    let covered = f64::from(bright + dark);
    if covered < MIN_PIECE_SHARE * (SAMPLES * SAMPLES) as f64 {
        return Some(None);
    }
    let is_white = f64::from(bright) >= MIN_WHITE_SHARE * covered;
    Some(Some(if is_white { Color::White } else { Color::Black }))
}

/// How each square of a board that cannot be read looks, in a line for the session log: what
/// `position` has there (`w`, `b` or `-`), the share of the square in another colour than
/// its own, that other colour and its own. Text, since pictures are never written. The
/// colours are in the picture's channel order.
pub fn survey(picture: &Picture<'_>, board: &BoardBox, is_flipped: bool, position: &Board) -> Option<String> {
    if !picture.fits() {
        return None;
    }
    let side = board.size / 8.0;
    let mut words = Vec::with_capacity(64);
    for square in Square::ALL {
        let corner = corner_of(square as usize, board, is_flipped);
        let own = square_colour(picture, corner, side)?;
        let mut others: Vec<[u8; 3]> = piece_samples(picture, corner, side)?
            .into_iter()
            .filter(|colour| difference(*colour, own) > SAME_COLOUR)
            .collect();
        others.sort_by_key(|colour| colour.iter().map(|value| u32::from(*value)).sum::<u32>());
        let share = others.len() * 100 / (SAMPLES * SAMPLES);
        let hex = |[a, b, c]: [u8; 3]| format!("{a:02x}{b:02x}{c:02x}");
        let other = others.get(others.len() / 2).map_or_else(|| "-".to_owned(), |colour| hex(*colour));
        let expected = match position.color_on(square) {
            None => '-',
            Some(Color::White) => 'w',
            Some(Color::Black) => 'b',
        };
        words.push(format!("{square}{expected}{share}:{other}/{}", hex(own)));
    }
    Some(words.join(" "))
}

/// The top left corner of the square with index `index`.
fn corner_of(index: usize, board: &BoardBox, is_flipped: bool) -> (f64, f64) {
    let side = board.size / 8.0;
    let (file, rank) = (index % 8, index / 8);
    // Counted from the left and from the top of the picture.
    let (column, row) = if is_flipped { (7 - file, rank) } else { (file, 7 - rank) };
    (board.left + side * column as f64, board.top + side * row as f64)
}

/// Samples of the part of the square at `corner` where a piece stands.
fn piece_samples(picture: &Picture<'_>, corner: (f64, f64), side: f64) -> Option<Vec<[u8; 3]>> {
    let share =
        |step: usize| PIECE_SPAN.0 + (PIECE_SPAN.1 - PIECE_SPAN.0) * step as f64 / (SAMPLES - 1) as f64;
    (0..SAMPLES * SAMPLES)
        .map(|index| {
            let (across, down) = (index % SAMPLES, index / SAMPLES);
            picture.colour_at(corner.0 + side * share(across), corner.1 + side * share(down))
        })
        .collect()
}

/// A square's own colour, highlight included: the commonest one just inside its edge, where
/// a piece or a coordinate covers little.
fn square_colour(picture: &Picture<'_>, corner: (f64, f64), side: f64) -> Option<[u8; 3]> {
    let (near, far) = (side * RING_INSET, side * (1.0 - RING_INSET));
    let mut ring = Vec::with_capacity(RING_SAMPLES * 4);
    for step in 0..RING_SAMPLES {
        let along = near + (far - near) * step as f64 / (RING_SAMPLES - 1) as f64;
        for (dx, dy) in [(along, near), (along, far), (near, along), (far, along)] {
            ring.push(picture.colour_at(corner.0 + dx, corner.1 + dy)?);
        }
    }
    ring.iter()
        .max_by_key(|colour| ring.iter().filter(|other| difference(**colour, **other) <= SAME_COLOUR).count())
        .copied()
}

fn difference(first: [u8; 3], second: [u8; 3]) -> u32 {
    first.iter().zip(second).map(|(a, b)| u32::from(a.abs_diff(b))).sum()
}

/// Whether a board shows the position a move is about to be made in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// It does, but for at most one square away from the move.
    Shown,
    /// It does not: these squares show something else.
    Differs(Vec<Square>),
    /// The pieces there cannot be read well enough to tell.
    Unreadable,
}

/// How far the readings of one board are believed over the position given.
#[derive(Debug, Clone, Default)]
pub struct Trust {
    /// The board was once read just as the position had it.
    is_known: bool,
    /// The squares that differed when a move was last refused, and how many times in a row
    /// it was those.
    refused: Option<(Vec<Square>, u32)>,
}

/// How many times in a row a move is refused for the same squares. A wrong move list, read
/// again, comes out different; a piece set that is misread differs in the same way each time.
const MAX_SAME_REFUSALS: u32 = 2;

impl Trust {
    /// Judges `reading` against `board`, the position `own` is about to be played in.
    pub fn judge(&self, reading: &Reading, board: &Board, own: Move) -> Verdict {
        let squares = reading.contradictions(board, own);
        if squares.is_empty() {
            return Verdict::Shown;
        }
        let is_refused_enough = self
            .refused
            .as_ref()
            .is_some_and(|(refused, times)| *refused == squares && *times >= MAX_SAME_REFUSALS);
        if is_refused_enough || !(self.is_known || reading.mostly_shows(board)) {
            return Verdict::Unreadable;
        }
        Verdict::Differs(squares)
    }

    /// Notes that the board was read just as the position had it.
    pub fn confirm(&mut self) {
        *self = Self { is_known: true, refused: None };
    }

    /// Notes that a move was refused because `squares` differed.
    pub fn refuse(&mut self, squares: &[Square]) {
        let times = match &self.refused {
            Some((refused, times)) if refused == squares => times + 1,
            _ => 1,
        };
        self.refused = Some((squares.to_vec(), times));
    }
}

impl Reading {
    /// What stands on `square`.
    pub fn on(&self, square: Square) -> Option<Color> {
        self.squares.get(square as usize).copied().flatten()
    }

    /// The squares that do not show what `board` has on them.
    pub fn differences(&self, board: &Board) -> Vec<Square> {
        Square::ALL.into_iter().filter(|square| self.on(*square) != board.color_on(*square)).collect()
    }

    /// True when every square shows what `board` has on it.
    pub fn shows(&self, board: &Board) -> bool {
        Square::ALL.into_iter().all(|square| self.on(square) == board.color_on(square))
    }

    /// True when the reading is close enough to `board` that the pieces can clearly be read:
    /// a position a few moves off differs in a few squares, a piece set that cannot be read
    /// in most.
    fn mostly_shows(&self, board: &Board) -> bool {
        self.differences(board).len() * 4 <= board.occupied().len() as usize
    }

    /// The squares that show `own` is about to be played in the wrong position: those that
    /// differ from `board`, when they are the move's own or more than one. A single other
    /// square may be a mark or a hint drawn over it, and does not stop the move.
    pub fn contradictions(&self, board: &Board, own: Move) -> Vec<Square> {
        let differences = self.differences(board);
        let is_about_move = differences.iter().any(|square| [own.from, own.to].contains(square));
        if is_about_move || differences.len() > 1 { differences } else { Vec::new() }
    }

    /// What the board shows of `own`, played in `before_own`, and of the reply to it. Only
    /// for a board whose pieces can be read. `odd` are squares that read wrong before the
    /// move already, which say nothing now.
    ///
    /// One more square may read wrong, such as under an arrow drawn since, as long as the
    /// move or reply does not touch it and nothing else fits as well.
    pub fn after_move(&self, before_own: &Board, own: Move, odd: &[Square]) -> MoveReading {
        let unlike = |board: &Board| -> Vec<Square> {
            self.differences(board).into_iter().filter(|square| !odd.contains(square)).collect()
        };
        let is_one_elsewhere = |unlike: &[Square], touched: &[Square]| match unlike {
            [square] => !touched.contains(square),
            _ => false,
        };
        let own_squares = squares_of(before_own, own);
        let unlike_before = unlike(before_own);
        if unlike_before.is_empty() || is_one_elsewhere(&unlike_before, &own_squares) {
            return MoveReading::NotMade;
        }
        let mut after_own = before_own.clone();
        if notation::play(&mut after_own, own).is_err() {
            return MoveReading::Unclear;
        }
        let unlike_after = unlike(&after_own);
        // An opponent's piece that is gone may have moved to where it cannot be seen, and one
        // that appeared may have come from a square left out.
        let opponent = Some(after_own.side_to_move());
        let is_sign_of_reply = |square: &Square| {
            let (shown, expected) = (self.on(*square), after_own.color_on(*square));
            (shown.is_none() && expected == opponent) || (shown == opponent && !odd.is_empty())
        };
        if unlike_after.is_empty()
            || (is_one_elsewhere(&unlike_after, &own_squares) && !unlike_after.iter().any(is_sign_of_reply))
        {
            return MoveReading::Made;
        }
        let (mut exact, mut near) = (Vec::new(), Vec::new());
        for reply in notation::legal_moves(&after_own) {
            let mut after_reply = after_own.clone();
            if notation::play(&mut after_reply, reply).is_err() {
                continue;
            }
            // Promotions to different pieces look alike from here; the queen is nearly
            // always it.
            let promotion = reply.promotion.map(|_| Piece::Queen);
            let reply = Move { promotion, ..reply };
            let unlike_reply = unlike(&after_reply);
            let fitting = if unlike_reply.is_empty() {
                &mut exact
            } else if is_one_elsewhere(&unlike_reply, &squares_of(&after_own, reply)) {
                &mut near
            } else {
                continue;
            };
            if !fitting.contains(&reply) {
                fitting.push(reply);
            }
        }
        match (exact.as_slice(), near.as_slice()) {
            ([reply], _) | ([], [reply]) => MoveReading::Replied(*reply),
            _ => MoveReading::Unclear,
        }
    }

    /// `squares` in words, as the board shows them: `b3 is empty, b6 has a black piece`.
    pub fn describe(&self, squares: &[Square]) -> String {
        squares
            .iter()
            .map(|square| match self.on(*square) {
                None => format!("{square} is empty"),
                Some(Color::White) => format!("{square} has a white piece"),
                Some(Color::Black) => format!("{square} has a black piece"),
            })
            .collect::<Vec<_>>()
            .join(", ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board_watch::{self, Reply, changed_squares, view};

    const SIDE: usize = 68;
    const WIDTH: usize = SIDE * 8 + 40;
    const MARGIN: usize = 20;
    const BOARD: BoardBox = BoardBox { left: 20.0, top: 20.0, size: (SIDE * 8) as f64 };

    /// Board colours: light, dark, and each of them highlighted.
    struct Theme {
        plain: [[u8; 3]; 2],
        marked: [[u8; 3]; 2],
    }

    const BROWN: Theme =
        Theme { plain: [[240, 217, 181], [181, 136, 99]], marked: [[205, 210, 106], [170, 162, 58]] };
    const GREEN: Theme =
        Theme { plain: [[235, 236, 208], [115, 149, 82]], marked: [[245, 246, 130], [185, 202, 67]] };

    /// What a plain `paint` leaves out.
    #[derive(Default)]
    struct Extras {
        /// A square with the red glow a site puts behind a king in check.
        glow: Option<Square>,
        /// A piece between squares: its colour, then its column and row in the picture.
        sliding: Option<(Color, f64, f64)>,
    }

    /// The colour of a piece's disc at `from_middle` squares from its middle, if it
    /// reaches that far.
    fn disc(piece: Color, from_middle: f64) -> Option<[u8; 3]> {
        match piece {
            Color::White if from_middle < 0.25 => Some([249, 249, 249]),
            Color::White if from_middle < 0.29 => Some([30, 30, 30]),
            Color::Black if from_middle < 0.04 => Some([236, 236, 236]),
            Color::Black if from_middle < 0.29 => Some([87, 84, 82]),
            _ => None,
        }
    }

    /// lichess's check mark: solid red in the middle, gone near the corners.
    fn glow_over(under: [u8; 3], from_middle: f64) -> [u8; 3] {
        // As a share of the way from the middle to a corner.
        let reach = from_middle / std::f64::consts::FRAC_1_SQRT_2;
        let alpha = ((0.89 - reach) / (0.89 - 0.25)).clamp(0.0, 1.0);
        let mix = |red: f64, below: u8| (red * alpha + f64::from(below) * (1.0 - alpha)).round() as u8;
        [mix(231.0, under[0]), mix(0.0, under[1]), mix(0.0, under[2])]
    }

    /// A picture `width` pixels square with `board` drawn at `at`.
    fn paint_at(
        board: &Board,
        marked: &str,
        theme: &Theme,
        is_flipped: bool,
        (at, width): (&BoardBox, usize),
        extras: &Extras,
    ) -> Vec<u8> {
        let mut data = vec![40u8; width * width * 4];
        let side = at.size / 8.0;
        for (index, pixel) in data.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let x = ((index % width) as f64 - at.left) / side;
            let y = ((index / width) as f64 - at.top) / side;
            if !(0.0..8.0).contains(&x) || !(0.0..8.0).contains(&y) {
                continue;
            }
            let (column, row) = (x as usize, y as usize);
            let (file, rank) = if is_flipped { (7 - column, row) } else { (column, 7 - row) };
            let square = Square::index(rank * 8 + file);
            let is_marked = marked.split_whitespace().any(|name| name == square.to_string());
            let colours = if is_marked { theme.marked } else { theme.plain };
            let from_middle = (x.fract() - 0.5).hypot(y.fract() - 0.5);
            let mut colour = colours[(column + row) % 2];
            if extras.glow == Some(square) {
                colour = glow_over(colour, from_middle);
            }
            if let Some(piece) = board.color_on(square) {
                colour = disc(piece, from_middle).unwrap_or(colour);
            }
            if let Some((piece, across, down)) = extras.sliding {
                colour = disc(piece, (x - across - 0.5).hypot(y - down - 0.5)).unwrap_or(colour);
            }
            pixel[..3].copy_from_slice(&colour);
        }
        data
    }

    /// A picture of `board`: pieces as discs with an outline, `marked` squares highlighted.
    fn paint(board: &Board, marked: &str, theme: &Theme, is_flipped: bool) -> Vec<u8> {
        paint_at(board, marked, theme, is_flipped, (&BOARD, WIDTH), &Extras::default())
    }

    fn picture(data: &[u8]) -> Picture<'_> {
        Picture { width: WIDTH, height: WIDTH, bytes_per_pixel: 4, bytes_per_row: WIDTH * 4, data }
    }

    fn reading(board: &Board, marked: &str) -> Reading {
        read(&picture(&paint(board, marked, &BROWN, false)), &BOARD, false).expect("a reading")
    }

    fn after(board: &Board, list: &str) -> Board {
        let mut board = board.clone();
        for word in list.split_whitespace() {
            let mv = notation::parse_move(&board, word).expect(word);
            notation::play(&mut board, mv).expect(word);
        }
        board
    }

    fn mv(board: &Board, word: &str) -> Move {
        notation::parse_move(board, word).expect(word)
    }

    #[test]
    fn pieces_are_read_from_both_sides_and_through_highlights() {
        let board = after(&Board::default(), "e4 d5 exd5 Qxd5 Nc3");
        for theme in [BROWN, GREEN] {
            for is_flipped in [false, true] {
                let data = paint(&board, "b1 c3 d5 e4 a5", &theme, is_flipped);
                let reading = read(&picture(&data), &BOARD, is_flipped).expect("a reading");
                assert_eq!(reading.differences(&board), Vec::new(), "flipped {is_flipped}");
                assert!(reading.shows(&board));
            }
        }
    }

    #[test]
    fn coloured_dots_are_not_pieces_and_a_board_off_the_picture_is_not_read() {
        let board = Board::default();
        let mut data = paint(&board, "", &BROWN, false);
        // A green move dot in the middle of e4 (column 4, row 4 from the top).
        for y in 0..20 {
            for x in 0..20 {
                let start = ((MARGIN + 4 * SIDE + 24 + y) * WIDTH + MARGIN + 4 * SIDE + 24 + x) * 4;
                data[start..start + 3].copy_from_slice(&[100, 111, 64]);
            }
        }
        assert!(read(&picture(&data), &BOARD, false).expect("a reading").shows(&board));
        assert_eq!(read(&picture(&data), &BoardBox { left: 100.0, ..BOARD }, false), None);
    }

    #[test]
    fn a_move_and_every_kind_of_reply_are_told_apart() {
        let cases = [
            ("", "e4", "e5"),
            ("e4 d5", "exd5", "Qxd5"),
            ("e4 e5 Nf3 Nc6 Bc4 Bc5 c3 Nf6 d3 d6", "Nbd2", "O-O"),
            ("e4 a6 e5 a5", "d4", "a4"),
            ("a3 e5 a4 e4", "d4", "exd3"),
        ];
        for (start, own, reply) in cases {
            let board = after(&Board::default(), start);
            let own_move = mv(&board, own);
            let made = after(&board, own);
            let replied = after(&made, reply);
            assert_eq!(reading(&board, "").after_move(&board, own_move, &[]), MoveReading::NotMade, "{own}");
            assert_eq!(reading(&made, "").after_move(&board, own_move, &[]), MoveReading::Made, "{own}");
            assert_eq!(
                reading(&replied, "").after_move(&board, own_move, &[]),
                MoveReading::Replied(mv(&made, reply)),
                "{reply}"
            );
        }
        let board = Board::default();
        let elsewhere = after(&board, "d4 d5 c4");
        assert_eq!(reading(&elsewhere, "").after_move(&board, mv(&board, "e4"), &[]), MoveReading::Unclear);
    }

    #[test]
    fn a_promotion_by_the_opponent_is_taken_for_a_queen() {
        let board = Board::from_fen("8/8/8/8/8/K7/6p1/2k5 w - - 0 1", false).expect("fen");
        let made = after(&board, "Ka4");
        let replied = after(&made, "g1=N");
        assert_eq!(
            reading(&replied, "").after_move(&board, mv(&board, "Ka4"), &[]),
            MoveReading::Replied(mv(&made, "g1=Q"))
        );
    }

    /// The game of 2026-12-25: the bishop went from f8 to c5 while g7 lost its mark, and the
    /// changed squares alone said Bg7.
    #[test]
    fn a_mark_leaving_a_square_is_not_taken_for_the_reply() {
        let board = after(&Board::default(), "e4 c6 d4 d5 e5 f6 Nf3 fxe5 dxe5 Bf5 Nd4 e6 Nxf5 exf5 Bd3 g6");
        let own = mv(&board, "O-O");
        let made = after(&board, "O-O");
        let shot = |position: &Board, marked: &str| {
            view(&picture(&paint(position, marked, &GREEN, false)), &BOARD, false).expect("a view")
        };
        let before = shot(&board, "g7 g6");
        let first = shot(&made, "e1 g1");
        let now = shot(&after(&made, "Bc5"), "f8 c5");
        let marked = [Square::G7, Square::G6];
        assert_eq!(
            board_watch::reply_shown(&board, own, &before, &first, &now, &marked),
            Reply::Seen(mv(&made, "Bc5"))
        );
        assert_eq!(board_watch::reply_shown(&board, own, &before, &first, &first, &marked), Reply::NotYet);
        assert_eq!(board_watch::reply_shown(&board, own, &before, &before, &before, &marked), Reply::NotMade);
    }

    #[test]
    fn pieces_that_cannot_be_read_fall_back_to_the_changed_squares() {
        let board = Board::default();
        let made = after(&board, "e4");
        // Pieces of a colour no piece has: nothing is read, but the squares still change.
        let shot = |position: &Board| {
            let mut data = paint(position, "", &BROWN, false);
            for pixel in
                data.as_chunks_mut::<4>().0.iter_mut().filter(|pixel| pixel[0] == pixel[2] || pixel[0] == 87)
            {
                pixel[..3].copy_from_slice(&[200, 30, 90]);
            }
            view(&picture(&data), &BOARD, false).expect("a view")
        };
        let (before, first, now) = (shot(&board), shot(&made), shot(&after(&made, "e5")));
        assert!(!before.reading.shows(&board));
        assert_eq!(changed_squares(&first, &now), [Square::E5, Square::E7]);
        assert_eq!(
            board_watch::reply_shown(&board, mv(&board, "e4"), &before, &first, &now, &[]),
            Reply::Seen(mv(&made, "e5"))
        );
    }

    #[test]
    fn a_move_in_the_wrong_position_is_contradicted_and_one_odd_square_is_not() {
        let board = after(&Board::default(), "e4 e5");
        let own = mv(&board, "Nf3");
        assert_eq!(reading(&board, "").contradictions(&board, own), Vec::new());
        // The knight is not on g1 any more.
        let shown = reading(&after(&board, "Nf3 Nc6"), "");
        let squares = shown.contradictions(&board, own);
        assert_eq!(squares, [Square::G1, Square::F3, Square::C6, Square::B8]);
        assert_eq!(
            shown.describe(&squares),
            "g1 is empty, f3 has a white piece, c6 has a black piece, b8 is empty"
        );
        // One square elsewhere may be drawn over; the move's own may not.
        let mut odd = reading(&board, "");
        odd.squares[Square::A5 as usize] = Some(Color::Black);
        assert_eq!(odd.contradictions(&board, own), Vec::new());
        let mut covered = reading(&board, "");
        covered.squares[Square::F3 as usize] = Some(Color::Black);
        assert_eq!(covered.contradictions(&board, own), [Square::F3]);
    }

    #[test]
    fn castling_and_en_passant_are_followed_from_either_side() {
        let cases = [
            ("d4 d5 Nc3 Nc6 Bf4 Bf5 Qd2 Qd7", "O-O-O", "O-O-O"),
            ("e4 a6 e5 d5", "exd6", "cxd6"),
            ("e4 a6 e5", "d5", "exd6"),
            ("e4 e5 Nf3 Nc6 Bc4 Bc5 c3", "Nf6", "O-O"),
        ];
        for is_flipped in [false, true] {
            for (start, own, reply) in cases {
                let board = after(&Board::default(), start);
                let own_move = mv(&board, own);
                let made = after(&board, own);
                let replied = after(&made, reply);
                let seen = |position: &Board| {
                    let data = paint(position, "", &BROWN, is_flipped);
                    let reading = read(&picture(&data), &BOARD, is_flipped).expect("a reading");
                    reading.after_move(&board, own_move, &[])
                };
                assert_eq!(seen(&board), MoveReading::NotMade, "{own}, flipped {is_flipped}");
                assert_eq!(seen(&made), MoveReading::Made, "{own}, flipped {is_flipped}");
                assert_eq!(
                    seen(&replied),
                    MoveReading::Replied(mv(&made, reply)),
                    "{own} {reply}, flipped {is_flipped}"
                );
            }
        }
    }

    #[test]
    fn a_king_is_read_over_the_glow_of_a_check() {
        // White's king on e1 after Qh4+, black's on e8 after Bb5+.
        let cases = [("e4 e5 f4 Qh4+", Square::E1), ("e4 d6 Bb5+", Square::E8)];
        for (moves, king) in cases {
            let board = after(&Board::default(), moves);
            for theme in [BROWN, GREEN] {
                for is_flipped in [false, true] {
                    let extras = Extras { glow: Some(king), ..Extras::default() };
                    let data = paint_at(&board, "", &theme, is_flipped, (&BOARD, WIDTH), &extras);
                    let reading = read(&picture(&data), &BOARD, is_flipped).expect("a reading");
                    assert_eq!(reading.differences(&board), Vec::new(), "{moves}, flipped {is_flipped}");
                }
            }
        }
    }

    #[test]
    fn boards_of_other_sizes_at_fractional_positions_are_read() {
        let board = after(&Board::default(), "e4 d5 exd5 Qxd5 Nc3 Qa5 Nf3");
        for side in [40.0, 47.25, 63.5, 96.0, 120.0] {
            let at = BoardBox { left: 20.4, top: 20.7, size: side * 8.0 };
            let width = at.size as usize + 40;
            for is_flipped in [false, true] {
                let data = paint_at(&board, "f3 g1", &GREEN, is_flipped, (&at, width), &Extras::default());
                let shot = Picture {
                    width,
                    height: width,
                    bytes_per_pixel: 4,
                    bytes_per_row: width * 4,
                    data: &data,
                };
                let reading = read(&shot, &at, is_flipped).expect("a reading");
                assert_eq!(reading.differences(&board), Vec::new(), "side {side}, flipped {is_flipped}");
            }
        }
    }

    #[test]
    fn a_piece_halfway_between_squares_is_not_taken_for_a_move() {
        let board = Board::default();
        let own = mv(&board, "e4");
        let made = after(&board, "e4");
        // The reply's pawn is drawn apart from the board, on its way from e7 to e6.
        let without_pawn = made.to_string().replacen("pppppppp", "pppp1ppp", 1);
        let without_pawn = Board::from_fen(&without_pawn, false).expect("fen");
        let at_row = |row: f64| {
            let extras = Extras { sliding: Some((Color::Black, 4.0, row)), ..Extras::default() };
            let data = paint_at(&without_pawn, "", &BROWN, false, (&BOARD, WIDTH), &extras);
            read(&picture(&data), &BOARD, false).expect("a reading").after_move(&board, own, &[])
        };
        assert_eq!(at_row(1.25), MoveReading::Made);
        assert_eq!(at_row(1.5), MoveReading::Unclear);
        assert_eq!(at_row(1.75), MoveReading::Replied(mv(&made, "e6")));
    }

    #[test]
    fn one_square_drawn_over_after_the_move_does_not_end_the_watch() {
        let board = Board::default();
        let own = mv(&board, "e4");
        let made = after(&board, "e4");
        let with = |position: &Board, square: Square, shown: Option<Color>| {
            let mut reading = reading(position, "");
            reading.squares[square as usize] = shown;
            reading.after_move(&board, own, &[])
        };
        // An arrow over an own piece, a badge on an empty square.
        assert_eq!(with(&board, Square::A1, None), MoveReading::NotMade);
        assert_eq!(with(&made, Square::A1, None), MoveReading::Made);
        assert_eq!(with(&made, Square::H5, Some(Color::White)), MoveReading::Made);
        let replied = after(&made, "e5");
        assert_eq!(with(&replied, Square::A1, None), MoveReading::Replied(mv(&made, "e5")));
        // A reply that lands under it is not guessed.
        assert_eq!(with(&replied, Square::E5, None), MoveReading::Unclear);
    }

    #[test]
    fn a_square_that_read_wrong_before_the_move_is_left_out() {
        let board = Board::default();
        let own = mv(&board, "e4");
        let made = after(&board, "e4");
        let seen = |position: &Board, hidden: Square| {
            let mut reading = reading(position, "");
            reading.squares[hidden as usize] = None;
            reading.after_move(&board, own, &[hidden])
        };
        assert_eq!(seen(&board, Square::B8), MoveReading::NotMade);
        assert_eq!(seen(&made, Square::B8), MoveReading::Made);
        assert_eq!(seen(&after(&made, "e5"), Square::B8), MoveReading::Replied(mv(&made, "e5")));
        // The hidden piece itself moves: only the knight on b8 reaches c6.
        assert_eq!(seen(&after(&made, "Nc6"), Square::B8), MoveReading::Replied(mv(&made, "Nc6")));
    }

    #[test]
    fn a_wrong_position_is_refused_from_the_first_move_on() {
        let given = after(&Board::default(), "e4 e5");
        let own = mv(&given, "Nf3");
        // Two moves are missing from the list given.
        let shown = reading(&after(&given, "Nc3 Nc6"), "");
        let mut trust = Trust::default();
        let Verdict::Differs(squares) = trust.judge(&shown, &given, own) else {
            panic!("a board never read before is refused too");
        };
        assert_eq!(squares.len(), 4);
        assert_eq!(trust.judge(&reading(&given, ""), &given, own), Verdict::Shown);
        // Lists that are wrong in different ways are refused each time.
        let other = after(&Board::default(), "d4 e5");
        let other_own = mv(&other, "Nf3");
        for _ in 0..3 {
            trust.refuse(&squares);
            let Verdict::Differs(others) = trust.judge(&shown, &other, other_own) else {
                panic!("a new wrong list is refused");
            };
            trust.refuse(&others);
            assert!(matches!(trust.judge(&shown, &given, own), Verdict::Differs(_)));
        }
    }

    #[test]
    fn a_piece_set_that_cannot_be_read_does_not_block_the_game() {
        let board = Board::default();
        let own = mv(&board, "e4");
        let blank = Reading { squares: vec![None; 64] };
        let mut trust = Trust::default();
        assert_eq!(trust.judge(&blank, &board, own), Verdict::Unreadable);
        // Read well once, then the piece set was changed: refused twice, then let through.
        trust.confirm();
        for _ in 0..2 {
            let Verdict::Differs(squares) = trust.judge(&blank, &board, own) else {
                panic!("a board read before is believed");
            };
            trust.refuse(&squares);
        }
        assert_eq!(trust.judge(&blank, &board, own), Verdict::Unreadable);
        trust.confirm();
        assert!(matches!(trust.judge(&blank, &board, own), Verdict::Differs(_)));
    }

    #[test]
    fn a_reply_by_the_one_piece_that_reads_wrong_is_seen() {
        let board = after(&Board::default(), "e4 d6");
        let own = mv(&board, "d4");
        let made = after(&board, "d4");
        let shot = |position: &Board, king: Square, shown: Option<Color>| {
            let data = paint(position, "", &BROWN, false);
            let mut view = view(&picture(&data), &BOARD, false).expect("a view");
            view.reading.squares[king as usize] = shown;
            view
        };
        // The black king reads as a white piece, or as nothing at all.
        for shown in [Some(Color::White), None] {
            let before = shot(&board, Square::E8, shown);
            let first = shot(&made, Square::E8, shown);
            let now = shot(&after(&made, "Kd7"), Square::D7, shown);
            let seen = |now| board_watch::reply_shown(&board, own, &before, &first, now, &[]);
            assert_eq!(seen(&first), Reply::NotYet);
            assert_eq!(seen(&now), Reply::Seen(mv(&made, "Kd7")), "{shown:?}");
        }
    }

    #[test]
    fn a_survey_names_every_square_and_fits_a_log_entry() {
        let board = after(&Board::default(), "e4");
        let data = paint(&board, "", &GREEN, true);
        let survey = survey(&picture(&data), &BOARD, true, &board).expect("a survey");
        assert_eq!(survey.split(' ').count(), 64);
        assert!(survey.chars().count() <= 2000, "{} characters", survey.chars().count());
        assert!(survey.contains("e2-0:-/ebecd0"), "{survey}");
        let e4 = survey.split(' ').find(|word| word.starts_with("e4w")).expect("e4");
        assert!(e4.ends_with(":f9f9f9/ebecd0"), "{e4}");
    }
}
