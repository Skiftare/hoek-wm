//! Pure physical-pixel geometry regression suite. No HWND, monitor enumeration,
//! DPI APIs or desktop operations. Native adapter conversion is verified separately.
use hoek_core::{Direction, Layout, Placement, Rect, WindowId};
use std::collections::{BTreeMap, BTreeSet};

fn tile(placements: &[Placement], id: WindowId) -> Placement {
    *placements.iter().find(|p| p.id == id).expect("known tile")
}

fn assert_invariants(layout: &Layout, area: Rect, tiles: &[Placement]) {
    let ids: BTreeSet<_> = tiles.iter().map(|p| p.id).collect();
    assert_eq!(ids.len(), layout.len());
    assert_eq!(tiles.len(), layout.len());
    let right = i64::from(area.x) + i64::from(area.width.max(0));
    let bottom = i64::from(area.y) + i64::from(area.height.max(0));
    for tile in tiles {
        let r = tile.rect;
        assert!(r.width >= 0 && r.height >= 0);
        let x2 = i64::from(r.x) + i64::from(r.width);
        let y2 = i64::from(r.y) + i64::from(r.height);
        assert!(i64::from(r.y) >= i64::from(area.y));
        assert!(y2 <= bottom);
        // visible is inner-viewport overlap, not full containment. The
        // Win32 host must choose which partially visible tiles to park.
        if tile.visible {
            assert!(r.width > 0 && r.height > 0);
            assert!(i64::from(r.x) < right && x2 > i64::from(area.x));
        }
    }
    if let Some(id) = layout.focused() {
        let p = tile(tiles, id);
        if area.width > 0 && area.height > 0 {
            assert!(p.visible, "focused tile lost: {area:?} {p:?}");
            assert!(p.rect.x >= area.x);
            assert!(i64::from(p.rect.x) + i64::from(p.rect.width) <= right);
            assert!(p.rect.y >= area.y);
            assert!(i64::from(p.rect.y) + i64::from(p.rect.height) <= bottom);
        }
    }
}

fn mixed_layout() -> Layout {
    let mut l = Layout::new(9, 48);
    for id in 1..=12 {
        assert!(l.add(WindowId(id)));
    }
    assert!(l.focus(WindowId(4)));
    assert!(l.stack_focused(Direction::Left));
    assert!(l.focus(WindowId(7)));
    assert!(l.stack_focused(Direction::Right));
    assert!(l.focus(WindowId(3)));
    l
}

#[test]
fn translation_does_not_change_camera_or_dimensions() {
    // Laptop, side monitor, above-primary monitor, and far negative
    // virtual-screen coordinates. No logical pixel conversion in Core.
    let base = Rect::new(0, 0, 1920, 1040);
    for (dx, dy) in [(-2560, 0), (1920, -1800), (-5120, -2400), (3840, 2160)] {
        let mut a = mixed_layout();
        let mut b = a.clone();
        let translated = Rect::new(dx, dy, base.width, base.height);
        for id in [3, 5, 12, 1, 8, 4, 7] {
            assert!(a.focus(WindowId(id)));
            assert!(b.focus(WindowId(id)));
            let pa = a.placements(base);
            let pb = b.placements(translated);
            assert_eq!(a.scroll_x(), b.scroll_x());
            assert_eq!(a.focused(), b.focused());
            assert_eq!(pa.len(), pb.len());
            for (p, q) in pa.iter().zip(&pb) {
                assert_eq!(p.id, q.id);
                assert_eq!((p.rect.width, p.rect.height, p.visible),
                           (q.rect.width, q.rect.height, q.visible));
                assert_eq!(p.rect.x + dx, q.rect.x);
                assert_eq!(p.rect.y + dy, q.rect.y);
            }
            assert_invariants(&b, translated, &pb);
            assert_eq!(b.placements(translated), pb);
        }
    }
}

#[test]
fn physical_sizes_and_requested_widths_not_implicitly_scaled() {
    let mut l = Layout::new(8, 48);
    assert!(l.add(WindowId(1)));
    assert!(l.add(WindowId(2)));
    let areas = [
        Rect::new(0, 0, 1280, 760),
        Rect::new(-1600, -120, 1600, 950),
        Rect::new(1280, -300, 1920, 1140),
        Rect::new(-2560, 800, 2560, 1520),
    ];
    // These dimensions can result from 100/125/150/200% DPI, but are
    // already physical work areas; the core must not apply DPI a second time.
    for area in areas {
        let p = l.placements(area);
        assert!(p.iter().all(|p| p.rect.width == (area.width - 16) * 48 / 100));
        assert!(p.iter().all(|p| p.rect.height == area.height - 16));
        assert_invariants(&l, area, &p);
    }
    let area = areas[0];
    let initial = tile(&l.placements(area), WindowId(2)).rect.width;
    assert!(l.resize_focused(720 - initial, area));
    for area in [areas[3], Rect::new(-420, 10, 420, 320), areas[0], areas[2]] {
        let p = l.placements(area);
        assert_eq!(tile(&p, WindowId(2)).rect.width, 720.min(area.width - 16));
        assert_invariants(&l, area, &p);
    }
}

#[test]
fn focus_identity_survives_hotplug_dpi_and_work_area_reflow() {
    let mut l = mixed_layout();
    let large = Rect::new(-2560, -60, 2560, 1400);
    let small = Rect::new(0, 0, 1366, 728);
    let changed = Rect::new(1920, -1080, 1920, 1018);
    assert!(l.focus(WindowId(8)));
    let expected = l.focused();
    for area in [large, small, changed, large, changed, small] {
        let p = l.placements(area);
        assert_eq!(l.focused(), expected);
        assert_invariants(&l, area, &p);
        assert_eq!(l.placements(area), p);
    }
    // A native work-area adjustment must not reset selected row memory.
    assert!(l.focus(WindowId(4)));
    l.placements(small);
    assert_eq!(l.focus_direction(Direction::Right), Some(WindowId(5)));
    l.placements(large);
    assert_eq!(l.focus_direction(Direction::Left), Some(WindowId(4)));
}

#[test]
fn focused_row_survives_degenerate_height_and_large_gaps() {
    let mut l = Layout::new(i32::MAX, 48);
    for id in 1..=32 {
        assert!(l.add(WindowId(id)));
        if id > 1 {
            assert!(l.stack_focused(Direction::Left));
        }
    }
    for h in [1, 2, 5, 31, 32, 63, 512, 0] {
        let area = Rect::new(-19, -40, 19, h);
        for id in [1, 15, 32, 17] {
            assert!(l.focus(WindowId(id)));
            let tiles = l.placements(area);
            assert_invariants(&l, area, &tiles);
            assert_eq!(tiles, l.placements(area));
            assert!(tiles.iter().map(|t| t.rect.height).sum::<i32>() <= h);
            // Empty physical intervals are permitted on a one-pixel work
            // area; positive intervals must not overlap any other row.
            let rows: Vec<_> = tiles.iter().filter(|t| t.rect.height > 0).collect();
            for pair in rows.windows(2) {
                assert!(pair[0].rect.y + pair[0].rect.height <= pair[1].rect.y);
            }
        }
    }
}

#[test]
fn independent_desktop_layout_state_is_not_affected_by_slot_order() {
    // Test the core's independent layout contract, not the native GUID
    // enumeration/manager. Stable opaque keys stand in for OS desktop GUIDs.
    let keys = [0x100u128, 0x200, 0x300];
    let mut layouts: BTreeMap<u128, Layout> = keys.into_iter()
        .map(|k| (k, mixed_layout())).collect();
    let r = Rect::new(-1600, 0, 1600, 900);
    let baseline = layouts.get_mut(&keys[1]).unwrap().placements(r);
    let selected = layouts[&keys[1]].focused();
    // Simulate user reordering GUIDs externally. Reordering itself must not
    // move state: the caller chooses the map key, never a numbered slot.
    let order = [keys[2], keys[0], keys[1]];
    let active = layouts.get_mut(&order[0]).unwrap();
    assert!(active.focus(WindowId(12)));
    assert!(active.remove(WindowId(3)));
    assert!(active.add(WindowId(40)));
    let p = active.placements(r);
    assert_invariants(active, r, &p);
    assert_eq!(layouts.get_mut(&order[2]).unwrap().placements(r), baseline);
    assert_eq!(layouts[&order[2]].focused(), selected);
}
