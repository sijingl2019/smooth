//! Where the islands of one screen go.
use crate::state::State;
use crate::ui::Ctx;
use crate::views::bar;
use smooth_compose::painter::Shared;
use smooth_core::config::{Edge, Island, Place};
use smooth_core::layout::{fit_apps, grow, row, Item, Placed};
use smooth_core::{rect, Rect};
use std::cmp::Ordering;

pub const GAP: f32 = 8.0;
pub const MARGIN: f32 = 8.0;
/// The strip kept free for the bar.
pub const STRIP: f32 = bar::PILL_H + MARGIN * 2.0 - 4.0;

/// Places in units of the interface, on a screen of `w`×`h` such units. Fills in `ctx.apps`.
/// `grown`: an island that has turned into a panel of that size; the others make room for it.
pub fn islands(st: &State, sh: &Shared, ctx: &mut Ctx, grown: Option<(Island, (f32, f32))>) -> Vec<(Island, Rect)> {
    let edge = st.cfg.bar.edge;
    let list = |ctx: &Ctx, p: Place| -> Vec<Item<Island>> {
        let all = st.cfg.bar.at(p).map(|i| Item { kind: i, w: if i == Island::Apps { 0.0 } else { bar::size(st, sh, *ctx, i).0 } });
        // Keep the user's position in the order even when all favourite apps are closed.
        all.filter(|i| i.kind != Island::Tray || i.w > 0.0).collect()
    };
    let (left, right) = corners(list(ctx, Place::TopLeft), list(ctx, Place::TopRight), ctx.w);
    // With the bar at the top as well, the apps stay in the middle between the two.
    let beside = if edge == Edge::Top { left.last().map_or(0.0, |p| p.x + p.w).max(right.first().map_or(0.0, |p| ctx.w - p.x)) * 2.0 } else { 0.0 };

    let order: Vec<Island> = st.cfg.bar.at(Place::Bar).collect();
    let mid = order.iter().position(|i| *i == Island::Pill).or_else(|| order.iter().position(|i| *i == Island::Apps)).unwrap_or(0);
    let mut items = list(ctx, Place::Bar);
    // The apps take what the others leave.
    let n = st.tasks_on(ctx.monitor).len();
    loop {
        let others: f32 = items.iter().filter(|i| i.kind != Island::Apps).map(|i| i.w + GAP).sum();
        let (least, room) = (10.0 + bar::SLOT, ctx.w - MARGIN * 2.0 - others - beside);
        ctx.apps = fit_apps(n, bar::SLOT, least, room);
        if ctx.apps >= n.min(4) && room >= least {
            break;
        }
        // Too tight: apps matter more than the widgets, and those furthest from the pill go first.
        let far = |i: &Item<Island>| order.iter().position(|o| *o == i.kind).unwrap_or(mid).abs_diff(mid);
        let Some(out) = items.iter().filter(|i| !i.kind.fixed()).max_by_key(|i| far(i)).map(|i| i.kind) else { break };
        items.retain(|i| i.kind != out);
    }
    for i in items.iter_mut().filter(|i| i.kind == Island::Apps) {
        i.w = bar::size(st, sh, *ctx, Island::Apps).0;
    }
    // At the end of the row, the button for the desktop goes to the corner, where Windows has its own. The rest stays in the middle.
    let corner = items.pop_if(|i| i.kind == Island::ShowDesktop && beside == 0.0).map(|i| Placed { kind: i.kind, x: (ctx.w - MARGIN - i.w).floor(), w: i.w });
    let mut placed = row(&items, ctx.w, GAP);
    let corner = corner.filter(|c| {
        let room = placed.last().is_none_or(|p| p.x + p.w + GAP <= c.x);
        if !room {
            items.push(Item { kind: c.kind, w: c.w });
            placed = row(&items, ctx.w, GAP);
        }
        room
    });
    if let Some((i, s)) = grown {
        // A panel stays over its island, and one from the side opens away from the pill.
        let at = order.iter().position(|o| *o == i).unwrap_or(mid);
        let hold = match at.cmp(&mid) {
            Ordering::Less => 1.0,
            Ordering::Equal => 0.5,
            Ordering::Greater => 0.0,
        };
        placed = grow(&placed, i, s.0, hold, ctx.w, GAP, MARGIN);
    }
    let (left, right) = match grown {
        // In a corner they open towards the middle.
        Some((i, s)) => (grow(&left, i, s.0, 0.0, ctx.w, GAP, MARGIN), grow(&right, i, s.0, 1.0, ctx.w, GAP, MARGIN)),
        None => (left, right),
    };
    // Like everything next to a panel, it leaves when there is no room for both.
    placed.extend(corner.filter(|c| placed.last().is_none_or(|p| p.x + p.w + GAP <= c.x)));
    let mut rows = [(edge, placed), (Edge::Top, left), (Edge::Top, right)];
    if let Some(k) = grown.and_then(|g| rows.iter().position(|r| r.1.iter().any(|p| p.kind == g.0))) {
        let (at, taken) = rows[k].clone();
        for (_, row) in rows.iter_mut().enumerate().filter(|(n, r)| *n != k && r.0 == at).map(|(_, r)| r) {
            row.retain(|p| taken.iter().all(|t| p.x >= t.x + t.w + GAP || t.x >= p.x + p.w + GAP));
        }
    }
    let place = |edge: Edge, p: Placed<Island>| {
        let bottom = edge == Edge::Bottom;
        let line = if bottom { ctx.h - MARGIN - bar::PILL_H / 2.0 } else { MARGIN + bar::PILL_H / 2.0 };
        let rest = if p.kind == Island::Pill { bar::PILL_H } else { bar::H };
        let h = match grown {
            Some((i, s)) if i == p.kind => s.1,
            _ if p.kind == Island::Pill => bar::pill_height(st),
            _ => bar::H,
        };
        // Panels grow away from the edge.
        (p.kind, rect(p.x, if bottom { line + rest / 2.0 - h } else { line - rest / 2.0 }, p.w, h))
    };
    rows.into_iter().flat_map(|(edge, row)| row.into_iter().map(move |p| place(edge, p))).collect()
}

/// The rows in the two corners at the top. If both do not fit next to each other, the widgets closest to the middle go first.
fn corners(mut left: Vec<Item<Island>>, mut right: Vec<Item<Island>>, width: f32) -> (Vec<Placed<Island>>, Vec<Placed<Island>>) {
    let total = |v: &[Item<Island>]| v.iter().map(|i| i.w + GAP).sum::<f32>();
    while total(&left) + total(&right) > width - 2.0 * MARGIN {
        let (l, r) = (left.iter().rposition(|i| !i.kind.fixed()), right.iter().position(|i| !i.kind.fixed()));
        match (l, r) {
            (Some(l), None) => drop(left.remove(l)),
            (Some(l), Some(_)) if total(&left) > total(&right) => drop(left.remove(l)),
            (_, Some(r)) => drop(right.remove(r)),
            (None, None) => break,
        }
    }
    let line = |v: Vec<Item<Island>>, mut x: f32| {
        v.into_iter()
            .map(|i| {
                let p = Placed { kind: i.kind, x, w: i.w };
                x += i.w + GAP;
                p
            })
            .collect()
    };
    let from = width - MARGIN + GAP - total(&right);
    (line(left, MARGIN), line(right, from))
}

/// The edge that something at this height belongs to: that of the bar, or the top if islands are there.
pub fn edge_at(st: &State, y: f32) -> Edge {
    let bar = &st.cfg.bar;
    if y < STRIP && bar.order.iter().any(|i| bar.edge_of(*i) == Edge::Top) {
        Edge::Top
    } else {
        bar.edge
    }
}

/// Keep the whole row clear, even when a notification makes the pill taller.
pub fn popover(st: &State, ctx: Ctx, from: Rect, size: (f32, f32)) -> Rect {
    let gap = if st.cfg.bar.magnify { 16.0 } else { 10.0 };
    let inset = MARGIN + bar::pill_height(st) + gap;
    let w = size.0.min((ctx.w - 2.0 * MARGIN).max(1.0));
    let h = size.1.min((ctx.h - inset - MARGIN).max(1.0));
    let x = (from.cx() - w / 2.0).clamp(MARGIN, (ctx.w - w - MARGIN).max(MARGIN));
    let y = if edge_at(st, from.y) == Edge::Bottom { ctx.h - inset - h } else { inset };
    rect(x, y, w, h)
}

/// A panel of size `s` that floats next to `from`, away from the edge.
pub fn above(st: &State, ctx: Ctx, from: Rect, s: (f32, f32), gap: f32) -> Rect {
    let x = (from.cx() - s.0 / 2.0).clamp(MARGIN, (ctx.w - s.0 - MARGIN).max(MARGIN));
    let bottom = ctx.h - MARGIN - bar::PILL_H;
    let y = if edge_at(st, from.y) == Edge::Bottom { from.y.min(bottom + 3.0) - gap - s.1 } else { from.bottom().max(MARGIN + bar::PILL_H - 3.0) + gap };
    rect(x, y.clamp(MARGIN, (ctx.h - s.1 - MARGIN).max(MARGIN)), s.0, s.1)
}
/// A menu at a point: beside the pointer, or next to the bar, never off the screen.
pub fn at(st: &State, ctx: Ctx, x: f32, y: f32, s: (f32, f32)) -> Rect {
    let bottom = edge_at(st, y) == Edge::Bottom;
    if if bottom { y > ctx.h - STRIP } else { y < STRIP } {
        return above(st, ctx, rect(x, if bottom { ctx.h - STRIP } else { STRIP - 1.0 }, 0.0, 0.0), s, 4.0);
    }
    let top = if y + s.1 > ctx.h - MARGIN { y - s.1 } else { y };
    rect(x.clamp(MARGIN, (ctx.w - s.0 - MARGIN).max(MARGIN)), top.clamp(MARGIN, (ctx.h - s.1 - MARGIN).max(MARGIN)), s.0, s.1)
}
pub fn middle(ctx: Ctx, s: (f32, f32)) -> Rect {
    rect(((ctx.w - s.0) / 2.0).round(), ((ctx.h - s.1) / 2.0 - 12.0).max(MARGIN).round(), s.0, s.1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use smooth_compose::Gfx;
    fn screen(w: f32, h: f32) -> (Ctx, State) {
        let look = smooth_platform::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: "en", accent: None };
        let mut st = State::new(Default::default(), look);
        // One row; the corners have tests of their own.
        st.cfg.bar.places = Island::ALL.iter().map(|i| (*i, Place::Bar)).collect();
        (Ctx { apps: 0, monitor: 0, w, h }, st)
    }
    #[test]
    fn only_the_apps_are_on_the_bar() {
        let sh = shared();
        for (w, h) in [(1920.0, 1080.0), (1366.0, 768.0), (1080.0, 1920.0)] {
            let (mut ctx, mut st) = screen(w, h);
            st.cfg.bar.places.clear();
            st.cfg.bar.order = vec![Island::Pill, Island::Apps, Island::Status, Island::Ai, Island::ShowDesktop];
            for edge in [Edge::Bottom, Edge::Top] {
                st.cfg.bar.edge = edge;
                let v = islands(&st, &sh, &mut ctx, None);
                let at = |i: Island| v.iter().find(|x| x.0 == i).unwrap().1;
                assert!((at(Island::Apps).cx() - w / 2.0).abs() <= 1.0);
                assert_eq!(at(Island::Apps).y > h / 2.0, edge == Edge::Bottom);
                assert_eq!((at(Island::Pill).x, at(Island::Pill).y), (MARGIN, MARGIN));
                assert_eq!(at(Island::ShowDesktop).right(), w - MARGIN);
                assert_eq!(at(Island::Status).right() + GAP, at(Island::Ai).x);
                for (n, a) in v.iter().enumerate() {
                    assert!(v[n + 1..].iter().all(|b| a.1.right() <= b.1.x || b.1.right() <= a.1.x || a.1.bottom() <= b.1.y || b.1.bottom() <= a.1.y), "{v:?}");
                }
            }
        }
    }
    #[test]
    fn panels_open_from_the_corner_of_their_island() {
        let sh = shared();
        let (mut ctx, mut st) = screen(1366.0, 768.0);
        st.cfg.bar.places.clear();
        let apps = |v: &[(Island, Rect)]| v.iter().find(|x| x.0 == Island::Apps).unwrap().1;
        let before = apps(&islands(&st, &sh, &mut ctx, None));
        for (i, s) in [(Island::Pill, (456.0, 640.0)), (Island::Status, (384.0, 500.0))] {
            let v = islands(&st, &sh, &mut ctx, Some((i, s)));
            let r = v.iter().find(|x| x.0 == i).unwrap().1;
            assert!(r.y - MARGIN < 4.0 && (r.w, r.h) == s);
            assert!(r.x >= MARGIN && r.right() <= ctx.w - MARGIN);
            assert_eq!(apps(&v), before, "the bar has nothing to do with it");
            let from = rect(r.x, MARGIN, 200.0, 48.0);
            for p in [popover(&st, ctx, from, s), above(&st, ctx, from, s, 10.0), at(&st, ctx, from.x, 20.0, s)] {
                assert!(p.y >= from.bottom() && p.bottom() <= ctx.h - MARGIN, "{p:?}");
            }
        }
        assert!(popover(&st, ctx, before, (640.0, 615.0)).bottom() < before.y);
    }
    #[test]
    fn full_corners_give_up_what_is_closest_to_the_middle() {
        let sh = shared();
        let (mut ctx, mut st) = screen(800.0, 600.0);
        st.cfg.bar.order = Island::ALL.to_vec();
        for i in Island::ALL {
            st.cfg.bar.places.insert(*i, if matches!(i, Island::Pill | Island::Cpu | Island::Memory) { Place::TopLeft } else { Place::TopRight });
        }
        let v = islands(&st, &sh, &mut ctx, None);
        for must in [Island::Pill, Island::Status, Island::Apps] {
            assert!(v.iter().any(|i| i.0 == must), "{must:?}");
        }
        let bar = &st.cfg.bar;
        let end = |p: Place| v.iter().filter(move |i| bar.place(i.0) == p);
        let (l, r) = (end(Place::TopLeft).map(|i| i.1.right()).fold(0.0, f32::max), end(Place::TopRight).map(|i| i.1.x).fold(800.0, f32::min));
        assert!(l + GAP <= r, "{v:?}");
    }
    fn shared() -> Shared {
        Gfx::fonts().unwrap()
    }
    #[test]
    fn tray_only_takes_space_for_visible_pins() {
        let sh = shared();
        let (mut ctx, mut st) = screen(1920.0, 1080.0);
        let original = islands(&st, &sh, &mut ctx, None);
        st.cfg.bar.toggle_tray_pin("app:chat:1");
        assert_eq!(islands(&st, &sh, &mut ctx, None), original);
        let mut icon = smooth_platform::tray::Icon::default();
        icon.pin_key = "app:chat:1".into();
        icon.image = Some(smooth_platform::image::Pixels { w: 1, h: 1, bgra: vec![255; 4] }.into());
        st.tray.push(icon);
        let shown = islands(&st, &sh, &mut ctx, None);
        assert!(shown.iter().any(|(i, r)| *i == Island::Tray && r.w > 0.0));
        st.tray[0].hidden = true;
        assert_eq!(islands(&st, &sh, &mut ctx, None), original);
        st.tray[0].hidden = false;
        assert_eq!(islands(&st, &sh, &mut ctx, None), shown);
        for i in 2..=30 {
            let mut other = st.tray[0].clone();
            other.pin_key = format!("app:chat:{i}");
            st.cfg.bar.toggle_tray_pin(&other.pin_key);
            st.tray.push(other);
        }
        let width = bar::size(&st, &sh, ctx, Island::Tray).0;
        assert!(width > 42.0 && width <= ctx.w * 0.2);
    }

    #[test]
    fn neighbours_make_room_for_an_open_panel() {
        let sh = shared();
        for (w, h) in [(1920.0, 1080.0), (2560.0, 1440.0), (1366.0, 768.0), (1080.0, 1920.0)] {
            for grown in [None, Some((Island::Pill, (456.0, 700.0))), Some((Island::Status, (384.0, 500.0)))] {
                let (mut ctx, st) = screen(w, h);
                let v = islands(&st, &sh, &mut ctx, grown);
                assert!(v.iter().any(|i| i.0 == Island::Pill));
                if let Some((i, s)) = grown {
                    let r = v.iter().find(|x| x.0 == i).unwrap().1;
                    assert_eq!((r.w, r.h), s);
                }
                for (i, r) in &v {
                    assert!(r.x >= 0.0 && r.right() <= w && r.y >= 0.0 && r.bottom() <= h, "{i:?} {r:?} on {w}x{h}");
                }
            }
        }
    }
    #[test]
    fn popovers_clear_the_bar_on_both_edges() {
        let sh = shared();
        for (w, h) in [(1920.0, 1080.0), (1366.0, 768.0), (800.0, 600.0), (540.0, 960.0)] {
            let (mut ctx, mut st) = screen(w, h);
            for edge in [Edge::Bottom, Edge::Top] {
                st.cfg.bar.edge = edge;
                let row = islands(&st, &sh, &mut ctx, None);
                for (_, from) in &row {
                    for size in [(640.0, 740.0), (800.0, 478.0), (384.0, 500.0)] {
                        let r = popover(&st, ctx, *from, size);
                        assert!(r.x >= MARGIN && r.right() <= w - MARGIN && r.y >= MARGIN && r.bottom() <= h - MARGIN, "{r:?} on {w}x{h}");
                        for (_, island) in &row {
                            match edge {
                                Edge::Bottom => assert!(r.bottom() + 10.0 <= island.y),
                                Edge::Top => assert!(r.y >= island.bottom() + 10.0),
                            }
                        }
                    }
                }
            }
        }
    }
    #[test]
    fn start_and_search_share_an_anchor() {
        let (ctx, mut st) = screen(1920.0, 1080.0);
        st.cfg.bar.magnify = false;
        let button = rect(902.0, 1033.0, 36.0, 32.0);
        for size in [(640.0, 615.0), (800.0, 478.0)] {
            let r = popover(&st, ctx, button, size);
            assert_eq!((r.w, r.h), size);
            assert_eq!(r.cx(), button.cx());
            assert_eq!(r.bottom(), ctx.h - MARGIN - bar::PILL_H - 10.0);
        }
    }
    #[test]
    fn the_button_for_the_desktop_goes_to_the_corner() {
        let sh = shared();
        let (mut ctx, mut st) = screen(1536.4, 864.0);
        let before = islands(&st, &sh, &mut ctx, None);
        st.cfg.bar.order.push(Island::ShowDesktop);
        let mut after = islands(&st, &sh, &mut ctx, None);
        let (i, r) = after.pop().unwrap();
        assert_eq!((i, r.w, r.h), (Island::ShowDesktop, bar::H, bar::H));
        assert!((ctx.w - MARGIN - 1.0..=ctx.w - MARGIN).contains(&r.right()));
        assert_eq!(after, before, "the others do not make room for it");
        // It gives way to a panel that needs its place.
        for (w, stays) in [(300.0, true), (1500.0, false)] {
            let v = islands(&st, &sh, &mut ctx, Some((Island::Pill, (w, 500.0))));
            assert_eq!(v.iter().any(|(i, _)| *i == Island::ShowDesktop), stays);
        }
        // Anywhere else, and without room to stand apart, it is one of the row.
        st.cfg.bar.order.rotate_right(1);
        let v = islands(&st, &sh, &mut ctx, None);
        assert_eq!((v[0].0, v[0].1.right() + GAP), (Island::ShowDesktop, v[1].1.x));
        st.cfg.bar.order.rotate_left(1);
        let w = before.last().unwrap().1.right() - before[0].1.x + 2.0 * MARGIN + GAP + bar::H;
        let v = islands(&st, &sh, &mut screen(w, 864.0).0, None);
        assert_eq!(v[v.len() - 2].1.right() + GAP, v[v.len() - 1].1.x);
    }
    #[test]
    fn a_full_bar_gives_up_widgets_before_apps() {
        let sh = shared();
        let mut st = screen(0.0, 0.0).1;
        // One that may stand apart from the row has a test of its own.
        st.cfg.bar.order = Island::ALL.iter().copied().filter(|i| *i != Island::ShowDesktop).collect();
        for w in [1920.0, 1366.0, 1080.0, 800.0] {
            let mut ctx = screen(w, 900.0).0;
            let v = islands(&st, &sh, &mut ctx, None);
            for must in [Island::Pill, Island::Status, Island::Apps] {
                assert!(v.iter().any(|i| i.0 == must), "{must:?} on {w}");
            }
            let (first, last) = (v[0].1, v[v.len() - 1].1);
            assert!(first.x >= MARGIN && (first.x - (w - last.right())).abs() <= 1.0, "{first:?} {last:?} on {w}");
        }
    }
    #[test]
    fn panels_and_menus_stay_on_the_screen() {
        let (ctx, st) = screen(1366.0, 768.0);
        for x in [0.0, 700.0, 1366.0] {
            let r = above(&st, ctx, rect(x, 720.0, 40.0, 40.0), (400.0, 600.0), 10.0);
            assert!(r.x >= MARGIN && r.right() <= ctx.w - MARGIN && r.y >= MARGIN && r.bottom() < 720.0);
            let r = at(&st, ctx, x, 767.0, (200.0, 300.0));
            assert!(r.x >= MARGIN && r.right() <= ctx.w - MARGIN && r.bottom() <= ctx.h);
        }
    }
}
