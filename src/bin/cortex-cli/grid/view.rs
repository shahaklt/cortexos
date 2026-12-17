//! Layout (tiling, focus movement) and drawing a vt100 screen into a ratatui buffer.

use super::keys::Dir;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};

pub const SIDEBAR: u16 = 26;

/// The sidebar only appears when the terminal is wide enough to keep the panes useful.
pub fn sidebar_width(total: u16) -> u16 {
    if total >= 70 { SIDEBAR } else { 0 }
}

fn split(total: u16, parts: usize) -> Vec<u16> {
    let parts = parts.max(1);
    let base = total as usize / parts;
    let extra = total as usize % parts;
    (0..parts).map(|i| (base + usize::from(i < extra)) as u16).collect()
}

/// Tiles `n` panes: cols = ceil(sqrt n), rows = ceil(n / cols); the last row stretches to full width.
pub fn tile(area: Rect, n: usize) -> Vec<Rect> {
    if n == 0 {
        return Vec::new();
    }
    let cols = (n as f64).sqrt().ceil() as usize;
    let rows = n.div_ceil(cols);
    let heights = split(area.height, rows);
    let mut out = Vec::with_capacity(n);
    let mut y = area.y;
    for (row, &height) in heights.iter().enumerate() {
        let count = if row + 1 == rows { n - cols * (rows - 1) } else { cols };
        let mut x = area.x;
        for width in split(area.width, count) {
            out.push(Rect { x, y, width, height });
            x += width;
        }
        y += height;
    }
    out
}

/// The pane's drawable area inside its one-cell border (at least 1x1).
pub fn inner(rect: Rect) -> (u16, u16, u16, u16) {
    let width = rect.width.saturating_sub(2).max(1);
    let height = rect.height.saturating_sub(2).max(1);
    (rect.x + 1, rect.y + 1, width, height)
}

/// Which pane lies in `dir` from `current`: the nearest by centre, preferring the same row or column.
pub fn move_focus(rects: &[Rect], current: usize, dir: Dir) -> usize {
    let Some(from) = rects.get(current) else { return current };
    let centre = |r: &Rect| (r.x as i32 * 2 + r.width as i32, r.y as i32 * 2 + r.height as i32);
    let (cx, cy) = centre(from);
    let mut best: Option<(i32, usize)> = None;
    for (i, r) in rects.iter().enumerate() {
        if i == current {
            continue;
        }
        let (x, y) = centre(r);
        let (along, across) = match dir {
            Dir::Left => (cx - x, (cy - y).abs()),
            Dir::Right => (x - cx, (cy - y).abs()),
            Dir::Up => (cy - y, (cx - x).abs()),
            Dir::Down => (y - cy, (cx - x).abs()),
        };
        if along <= 0 {
            continue;
        }
        let score = along + 3 * across;
        if best.is_none_or(|(s, _)| score < s) {
            best = Some((score, i));
        }
    }
    best.map_or(current, |(_, i)| i)
}

fn color(c: vt100::Color) -> Color {
    match c {
        vt100::Color::Default => Color::Reset,
        vt100::Color::Idx(i) => Color::Indexed(i),
        vt100::Color::Rgb(r, g, b) => Color::Rgb(r, g, b),
    }
}

fn cell_style(cell: &vt100::Cell) -> Style {
    let mut style = Style::default().fg(color(cell.fgcolor())).bg(color(cell.bgcolor()));
    let mut mods = Modifier::empty();
    if cell.bold() {
        mods |= Modifier::BOLD;
    }
    if cell.dim() {
        mods |= Modifier::DIM;
    }
    if cell.italic() {
        mods |= Modifier::ITALIC;
    }
    if cell.underline() {
        mods |= Modifier::UNDERLINED;
    }
    if cell.inverse() {
        mods |= Modifier::REVERSED;
    }
    style = style.add_modifier(mods);
    style
}

/// Copies the screen (with its current scrollback offset) into `buf` at (x, y), clipped to width x height.
pub fn draw_screen(screen: &vt100::Screen, buf: &mut Buffer, x: u16, y: u16, width: u16, height: u16) {
    for row in 0..height {
        let mut col = 0;
        while col < width {
            let Some(cell) = screen.cell(row, col) else {
                col += 1;
                continue;
            };
            if cell.is_wide_continuation() {
                col += 1;
                continue;
            }
            let text = cell.contents();
            let plain = text.is_empty() && cell.fgcolor() == vt100::Color::Default && cell.bgcolor() == vt100::Color::Default && !cell.inverse() && !cell.underline();
            if !plain && let Some(target) = buf.cell_mut((x + col, y + row)) {
                target.set_symbol(if text.is_empty() { " " } else { text });
                target.set_style(cell_style(cell));
            }
            col += if cell.is_wide() { 2 } else { 1 };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area() -> Rect {
        Rect { x: 26, y: 0, width: 174, height: 50 }
    }

    fn covers(rects: &[Rect], area: Rect) {
        let mut seen = vec![0u8; area.width as usize * area.height as usize];
        for r in rects {
            for y in r.y..r.y + r.height {
                for x in r.x..r.x + r.width {
                    seen[(y - area.y) as usize * area.width as usize + (x - area.x) as usize] += 1;
                }
            }
        }
        assert!(seen.iter().all(|&n| n == 1), "every cell covered exactly once");
    }

    #[test]
    fn tiling_shapes() {
        assert!(tile(area(), 0).is_empty());
        assert_eq!(tile(area(), 1), vec![area()]);
        let two = tile(area(), 2);
        assert_eq!(two.len(), 2);
        assert_eq!(two[0].height, 50, "two panes sit side by side");
        let three = tile(area(), 3);
        assert_eq!((three[0].y, three[2].y), (0, 25), "2 cols x 2 rows");
        assert_eq!(three[2].width, 174, "the last row stretches");
        let seven = tile(area(), 7);
        assert_eq!(seven.len(), 7);
        assert_eq!(seven[3].y, seven[0].y + seven[0].height);
        assert_eq!(seven[6].width, 174, "3 cols x 3 rows, one pane in the last row");
        let five = tile(area(), 5);
        assert_eq!((five[3].width, five[4].width), (87, 87));
        for n in 1..=16 {
            covers(&tile(area(), n), area());
        }
    }

    #[test]
    fn inner_is_inside_the_border() {
        let r = Rect { x: 10, y: 4, width: 20, height: 8 };
        assert_eq!(inner(r), (11, 5, 18, 6));
        assert_eq!(inner(Rect { x: 0, y: 0, width: 1, height: 1 }), (1, 1, 1, 1));
    }

    #[test]
    fn focus_moves_by_geometry() {
        let rects = tile(area(), 7);
        assert_eq!(move_focus(&rects, 0, Dir::Right), 1);
        assert_eq!(move_focus(&rects, 1, Dir::Left), 0);
        assert_eq!(move_focus(&rects, 0, Dir::Down), 3);
        assert_eq!(move_focus(&rects, 3, Dir::Up), 0);
        assert_eq!(move_focus(&rects, 0, Dir::Left), 0, "edge stays put");
        assert_eq!(move_focus(&rects, 2, Dir::Down), 5);
        assert_eq!(move_focus(&rects, 5, Dir::Down), 6, "wide last pane is below the right column");
        assert_eq!(move_focus(&rects, 6, Dir::Up), 4, "up from the stretched pane lands in the middle");
        assert_eq!(move_focus(&rects, 6, Dir::Down), 6);
    }

    #[test]
    fn screen_cells_land_in_the_buffer_with_styles() {
        let mut parser = vt100::Parser::new(vt100::Parser::DEFAULT_ROWS, vt100::Parser::DEFAULT_COLS, 0);
        parser.process(b"\x1b[1;31mred\x1b[0m \x1b[48;2;1;2;3mX\x1b[0m\xe4\xbd\xa0z");
        let rect = Rect { x: 0, y: 0, width: 20, height: 3 };
        let mut buf = Buffer::empty(rect);
        draw_screen(parser.screen(), &mut buf, 2, 1, 15, 2);
        assert_eq!(buf[(2, 1)].symbol(), "r");
        assert_eq!(buf[(2, 1)].fg, Color::Indexed(1));
        assert!(buf[(2, 1)].modifier.contains(Modifier::BOLD));
        assert_eq!(buf[(6, 1)].symbol(), "X");
        assert_eq!(buf[(6, 1)].bg, Color::Rgb(1, 2, 3));
        assert_eq!(buf[(7, 1)].symbol(), "你");
        assert_eq!(buf[(9, 1)].symbol(), "z", "the wide character's second cell is skipped");
        assert_eq!(buf[(0, 0)].symbol(), " ");
    }
}
