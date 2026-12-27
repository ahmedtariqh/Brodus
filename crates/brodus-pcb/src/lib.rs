use brodus_core::{CheckFinding, CopperZone, NetRule, Point, Project, Trace, Via};
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::collections::{BTreeMap, BinaryHeap, HashMap, HashSet};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RatsnestAirwire {
    pub net: String,
    pub from: Point,
    pub to: Point,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AutorouteReport {
    pub routed_nets: usize,
    pub unrouted_nets: usize,
    pub total_vias: usize,
    pub total_length_mm: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CopperPourCell {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FilledZone {
    pub net: String,
    pub layer: String,
    pub cells: Vec<CopperPourCell>,
    pub thermals: Vec<(Point, Point, f64)>,
}

fn layer_list(project: &Project) -> Vec<String> {
    if project.layers.is_empty() {
        vec!["F.Cu".to_string(), "B.Cu".to_string()]
    } else {
        project.layers.clone()
    }
}

fn pad_map_by_net(project: &Project) -> BTreeMap<String, Vec<(Point, f64)>> {
    let netlist = project.build_netlist();
    let mut nets: BTreeMap<String, Vec<(Point, f64)>> = BTreeMap::new();
    for c in &project.components {
        if c.dnp || !c.kind.is_physical() {
            continue;
        }
        for (pin, pt, dia, _) in c.pad_positions() {
            let key = format!("{}:{pin}", c.id);
            if let Some(net) = netlist.pin_to_net.get(&key) {
                nets.entry(net.clone()).or_default().push((pt, dia * 0.5));
            }
        }
    }
    nets
}

fn point_to_segment_dist(p: Point, a: Point, b: Point) -> f64 {
    let dx = b.x - a.x;
    let dy = b.y - a.y;
    let len2 = dx * dx + dy * dy;
    if len2 < 1e-12 {
        return p.dist(a);
    }
    let t = (((p.x - a.x) * dx + (p.y - a.y) * dy) / len2).clamp(0.0, 1.0);
    let proj = Point::new(a.x + t * dx, a.y + t * dy);
    p.dist(proj)
}

fn orient(a: Point, b: Point, c: Point) -> f64 {
    (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x)
}

fn on_segment(a: Point, b: Point, p: Point) -> bool {
    p.x >= a.x.min(b.x) - 1e-9
        && p.x <= a.x.max(b.x) + 1e-9
        && p.y >= a.y.min(b.y) - 1e-9
        && p.y <= a.y.max(b.y) + 1e-9
}

fn segments_intersect(a1: Point, a2: Point, b1: Point, b2: Point) -> bool {
    let o1 = orient(a1, a2, b1);
    let o2 = orient(a1, a2, b2);
    let o3 = orient(b1, b2, a1);
    let o4 = orient(b1, b2, a2);
    if (o1 * o2 < 0.0) && (o3 * o4 < 0.0) {
        return true;
    }
    (o1.abs() < 1e-9 && on_segment(a1, a2, b1))
        || (o2.abs() < 1e-9 && on_segment(a1, a2, b2))
        || (o3.abs() < 1e-9 && on_segment(b1, b2, a1))
        || (o4.abs() < 1e-9 && on_segment(b1, b2, a2))
}

fn segment_to_segment_dist(a1: Point, a2: Point, b1: Point, b2: Point) -> f64 {
    if segments_intersect(a1, a2, b1, b2) {
        return 0.0;
    }
    point_to_segment_dist(a1, b1, b2)
        .min(point_to_segment_dist(a2, b1, b2))
        .min(point_to_segment_dist(b1, a1, a2))
        .min(point_to_segment_dist(b2, a1, a2))
}

fn segment_intersects_aabb(a: Point, b: Point, min_x: f64, min_y: f64, max_x: f64, max_y: f64) -> bool {
    if (a.x >= min_x && a.x <= max_x && a.y >= min_y && a.y <= max_y)
        || (b.x >= min_x && b.x <= max_x && b.y >= min_y && b.y <= max_y)
    {
        return true;
    }
    let tl = Point::new(min_x, min_y);
    let tr = Point::new(max_x, min_y);
    let br = Point::new(max_x, max_y);
    let bl = Point::new(min_x, max_y);
    segments_intersect(a, b, tl, tr)
        || segments_intersect(a, b, tr, br)
        || segments_intersect(a, b, br, bl)
        || segments_intersect(a, b, bl, tl)
}

/// Layer-aware copper connectivity check:
/// - Traces only connect on the SAME layer (no false cross-layer shorts!).
/// - Vias and through-hole pads bridge across all copper layers.
/// - Supports physical pad/trace radius overlap and T-junctions (point-to-segment).
fn points_connected_by_copper(
    project: &Project,
    net: &str,
    a: Point,
    a_r: f64,
    b: Point,
    b_r: f64,
) -> bool {
    let layers = layer_list(project);
    let num_layers = layers.len();
    let layer_idx = |name: &str| -> Option<usize> { layers.iter().position(|l| l == name) };

    // Each copper element is either a single-layer trace segment or an all-layer through-hole disc (pad/via)
    // Nodes: 0 = pad a (all layers), 1 = pad b (all layers), 2.. = vias & trace segments
    enum CopperItem {
        Disc { pt: Point, r: f64, layer: Option<usize> },
        Seg { p1: Point, p2: Point, half_w: f64, layer: usize },
    }

    let mut items: Vec<CopperItem> = vec![
        CopperItem::Disc { pt: a, r: a_r.max(0.4), layer: None },
        CopperItem::Disc { pt: b, r: b_r.max(0.4), layer: None },
    ];

    for v in &project.vias {
        if v.net == net {
            items.push(CopperItem::Disc {
                pt: Point::new(v.x, v.y),
                r: (v.diameter * 0.5).max(0.35),
                layer: None,
            });
        }
    }

    for tr in &project.traces {
        if tr.net != net || tr.points.len() < 2 {
            continue;
        }
        let Some(li) = layer_idx(&tr.layer) else {
            continue;
        };
        let hw = (tr.width * 0.5).max(0.1);
        for w in tr.points.windows(2) {
            items.push(CopperItem::Seg {
                p1: w[0],
                p2: w[1],
                half_w: hw,
                layer: li,
            });
        }
    }

    let _ = num_layers;
    let n = items.len();
    let mut parent: Vec<usize> = (0..n).collect();
    fn find(p: &mut [usize], mut x: usize) -> usize {
        while p[x] != x {
            p[x] = p[p[x]];
            x = p[x];
        }
        x
    }
    fn unite(p: &mut [usize], u: usize, v: usize) {
        let ru = find(p, u);
        let rv = find(p, v);
        if ru != rv {
            p[rv] = ru;
        }
    }

    let touches = |u: &CopperItem, v: &CopperItem| -> bool {
        let eps = 0.05;
        match (u, v) {
            (
                CopperItem::Disc { pt: p1, r: r1, layer: l1 },
                CopperItem::Disc { pt: p2, r: r2, layer: l2 },
            ) => {
                if l1.is_some() && l2.is_some() && l1 != l2 {
                    return false;
                }
                p1.dist(*p2) <= r1 + r2 + eps
            }
            (
                CopperItem::Disc { pt, r, layer: ld },
                CopperItem::Seg { p1, p2, half_w, layer: ls },
            )
            | (
                CopperItem::Seg { p1, p2, half_w, layer: ls },
                CopperItem::Disc { pt, r, layer: ld },
            ) => {
                if let Some(l) = ld {
                    if l != ls {
                        return false;
                    }
                }
                point_to_segment_dist(*pt, *p1, *p2) <= r + half_w + eps
            }
            (
                CopperItem::Seg { p1: a1, p2: a2, half_w: wa, layer: la },
                CopperItem::Seg { p1: b1, p2: b2, half_w: wb, layer: lb },
            ) => {
                if la != lb {
                    return false;
                }
                segment_to_segment_dist(*a1, *a2, *b1, *b2) <= wa + wb + eps
            }
        }
    };

    for i in 0..n {
        for j in (i + 1)..n {
            if touches(&items[i], &items[j]) {
                unite(&mut parent, i, j);
            }
        }
    }

    find(&mut parent, 0) == find(&mut parent, 1)
}

/// Computes unrouted ratsnest airwires using Prim's MST per net.
pub fn compute_ratsnest(project: &Project) -> Vec<RatsnestAirwire> {
    let mut airwires = Vec::new();
    for (net, pads) in pad_map_by_net(project) {
        if pads.len() < 2 {
            continue;
        }
        let mut visited = vec![false; pads.len()];
        visited[0] = true;
        for _ in 1..pads.len() {
            let mut best: Option<(usize, usize, f64)> = None;
            for i in 0..pads.len() {
                if !visited[i] {
                    continue;
                }
                for j in 0..pads.len() {
                    if visited[j] {
                        continue;
                    }
                    let d = pads[i].0.dist(pads[j].0);
                    if best.map(|b| d < b.2).unwrap_or(true) {
                        best = Some((i, j, d));
                    }
                }
            }
            if let Some((u, v, _)) = best {
                visited[v] = true;
                if !points_connected_by_copper(
                    project, &net, pads[u].0, pads[u].1, pads[v].0, pads[v].1,
                ) {
                    airwires.push(RatsnestAirwire {
                        net: net.clone(),
                        from: pads[u].0,
                        to: pads[v].0,
                    });
                }
            }
        }
    }
    airwires
}

/// Computes total copper trace length (mm) per net.
pub fn compute_net_lengths(project: &Project) -> BTreeMap<String, f64> {
    let mut lengths = BTreeMap::new();
    for tr in &project.traces {
        let seg_len: f64 = tr.points.windows(2).map(|w| w[0].dist(w[1])).sum();
        *lengths.entry(tr.net.clone()).or_insert(0.0) += seg_len;
    }
    lengths
}

/// Generates a copper pour / GND zone fill with non-net clearance avoidance and thermal-relief spokes.
pub fn generate_zone_fill(project: &Project, zone: &CopperZone, grid_mm: f64) -> FilledZone {
    let step = grid_mm.clamp(0.25, 1.0);
    let cols = (zone.width / step).floor().max(0.0) as usize;
    let rows = (zone.height / step).floor().max(0.0) as usize;
    let netlist = project.build_netlist();

    // Gather pads on board
    let mut other_pads: Vec<(Point, f64)> = Vec::new();
    let mut same_pads: Vec<(Point, f64)> = Vec::new();
    for c in &project.components {
        if c.dnp || !c.kind.is_physical() {
            continue;
        }
        for (pin, pt, dia, _) in c.pad_positions() {
            let pnet = netlist.pin_to_net.get(&format!("{}:{pin}", c.id));
            if pnet.map(String::as_str) == Some(zone.net.as_str()) {
                same_pads.push((pt, dia * 0.5));
            } else {
                other_pads.push((pt, dia * 0.5));
            }
        }
    }

    let mut grid = vec![vec![false; cols]; rows];
    let hatch_stride = zone
        .hatch_step_mm
        .map(|h| (h / step).round().max(1.0) as usize);

    for r in 0..rows {
        let cy = zone.y + (r as f64 + 0.5) * step;
        for c in 0..cols {
            if let Some(st) = hatch_stride {
                if (r % st != 0) && (c % st != 0) {
                    continue;
                }
            }
            let cx = zone.x + (c as f64 + 0.5) * step;
            let pt = Point::new(cx, cy);

            // Board edge clearance
            if cx < project.clearance
                || cy < project.clearance
                || cx > project.width - project.clearance
                || cy > project.height - project.clearance
            {
                continue;
            }
            // Keepouts
            let mut blocked = false;
            for ko in &project.rules.keepouts {
                if ko.layer.as_deref().map(|l| l == zone.layer).unwrap_or(true)
                    && cx >= ko.x
                    && cx <= ko.x + ko.width
                    && cy >= ko.y
                    && cy <= ko.y + ko.height
                {
                    blocked = true;
                    break;
                }
            }
            if blocked {
                continue;
            }
            // Different-net pads
            for &(p, pr) in &other_pads {
                if pt.dist(p) <= pr + zone.clearance + step * 0.5 {
                    blocked = true;
                    break;
                }
            }
            if blocked {
                continue;
            }
            // Same-net pad thermal antipad ring
            for &(p, pr) in &same_pads {
                if pt.dist(p) <= pr + zone.thermal_gap {
                    blocked = true;
                    break;
                }
            }
            if blocked {
                continue;
            }
            // Different-net traces on same layer
            for tr in &project.traces {
                if tr.net == zone.net || tr.layer != zone.layer {
                    continue;
                }
                for w in tr.points.windows(2) {
                    if point_to_segment_dist(pt, w[0], w[1]) <= tr.width * 0.5 + zone.clearance {
                        blocked = true;
                        break;
                    }
                }
                if blocked {
                    break;
                }
            }
            if blocked {
                continue;
            }
            // Different-net vias
            for v in &project.vias {
                if v.net != zone.net
                    && pt.dist(Point::new(v.x, v.y)) <= v.diameter * 0.5 + zone.clearance
                {
                    blocked = true;
                    break;
                }
            }
            if !blocked {
                grid[r][c] = true;
            }
        }
    }

    // Run-length merge contiguous horizontal strips
    let mut cells = Vec::new();
    for r in 0..rows {
        let mut c = 0;
        while c < cols {
            if !grid[r][c] {
                c += 1;
                continue;
            }
            let start = c;
            while c < cols && grid[r][c] {
                c += 1;
            }
            cells.push(CopperPourCell {
                x: zone.x + start as f64 * step,
                y: zone.y + r as f64 * step,
                w: (c - start) as f64 * step,
                h: step,
            });
        }
    }

    // Generate 4 orthogonal thermal relief spokes for same-net pads inside the zone
    let mut thermals = Vec::new();
    for &(p, pr) in &same_pads {
        if p.x >= zone.x
            && p.x <= zone.x + zone.width
            && p.y >= zone.y
            && p.y <= zone.y + zone.height
        {
            let reach = pr + zone.thermal_gap + step;
            for (dx, dy) in [(reach, 0.0), (-reach, 0.0), (0.0, reach), (0.0, -reach)] {
                let end = Point::new(p.x + dx, p.y + dy);
                let hits_other = other_pads
                    .iter()
                    .any(|&(op, or)| point_to_segment_dist(op, p, end) <= or + zone.clearance);
                if !hits_other {
                    thermals.push((p, end, zone.thermal_spoke_width));
                }
            }
        }
    }

    FilledZone {
        net: zone.net.clone(),
        layer: zone.layer.clone(),
        cells,
        thermals,
    }
}

/// Runs comprehensive Altium-style geometric PCB Design Rules Check (DRC).
pub fn run_drc(project: &Project) -> Vec<CheckFinding> {
    let mut findings = Vec::new();
    let layers = layer_list(project);
    let net_rules: HashMap<&str, &NetRule> = project
        .rules
        .nets
        .iter()
        .map(|r| (r.name.as_str(), r))
        .collect();
    let netlist = project.build_netlist();

    // Collect all physical pads for clearance checks
    let mut all_pads: Vec<(String, usize, String, Point, f64)> = Vec::new();
    for c in &project.components {
        if c.dnp || !c.kind.is_physical() {
            continue;
        }
        for (pin, pt, dia, _) in c.pad_positions() {
            let net = netlist
                .pin_to_net
                .get(&format!("{}:{pin}", c.id))
                .cloned()
                .unwrap_or_default();
            let r = dia * 0.5;
            if pt.x - r < 0.0
                || pt.y - r < 0.0
                || pt.x + r > project.width
                || pt.y + r > project.height
            {
                findings.push(CheckFinding {
                    severity: "error".into(),
                    code: "DRC_PAD_OUT_OF_BOUNDS".into(),
                    message: format!(
                        "Pad {}:{} at ({:.2}, {:.2}) extends outside board outline.",
                        c.id, pin, pt.x, pt.y
                    ),
                });
            }
            all_pads.push((c.id.clone(), pin, net, pt, r));
        }
    }

    // 1. Track width, layer validity, board edge, keepouts (exact segment-vs-AABB), pad-to-trace clearance
    for (idx, tr) in project.traces.iter().enumerate() {
        if !layers.iter().any(|l| l == &tr.layer) {
            findings.push(CheckFinding {
                severity: "error".into(),
                code: "DRC_UNKNOWN_LAYER".into(),
                message: format!("Trace #{idx} references unknown layer '{}'.", tr.layer),
            });
        }
        if let Some(rule) = net_rules.get(tr.net.as_str()) {
            if let Some(req_layer) = &rule.layer {
                if req_layer != &tr.layer {
                    findings.push(CheckFinding {
                        severity: "error".into(),
                        code: "DRC_NET_LAYER_MISMATCH".into(),
                        message: format!(
                            "Net {} must route on '{}' but trace #{idx} is on '{}'.",
                            tr.net, req_layer, tr.layer
                        ),
                    });
                }
            }
        }
        let req_width = net_rules
            .get(tr.net.as_str())
            .and_then(|r| r.min_width)
            .unwrap_or(project.min_width)
            .max(project.min_width);
        if tr.width + 1e-6 < req_width {
            findings.push(CheckFinding {
                severity: "error".into(),
                code: "DRC_TRACK_WIDTH".into(),
                message: format!(
                    "Trace #{idx} on net {} has width {:.3} mm < minimum {:.3} mm.",
                    tr.net, tr.width, req_width
                ),
            });
        }

        let half = tr.width * 0.5;
        let mut edge_hit = false;
        for pt in &tr.points {
            if pt.x - half < project.clearance
                || pt.y - half < project.clearance
                || pt.x + half > project.width - project.clearance
                || pt.y + half > project.height - project.clearance
            {
                findings.push(CheckFinding {
                    severity: "error".into(),
                    code: "DRC_BOARD_EDGE".into(),
                    message: format!(
                        "Trace #{idx} on net {} violates board edge clearance at ({:.2}, {:.2}).",
                        tr.net, pt.x, pt.y
                    ),
                });
                edge_hit = true;
                break;
            }
        }
        let _ = edge_hit;

        // Exact segment-vs-keepout AABB check
        'ko_loop: for ko in &project.rules.keepouts {
            if ko.layer.as_deref().map(|l| l == tr.layer).unwrap_or(true) {
                for seg in tr.points.windows(2) {
                    if segment_intersects_aabb(
                        seg[0],
                        seg[1],
                        ko.x - half,
                        ko.y - half,
                        ko.x + ko.width + half,
                        ko.y + ko.height + half,
                    ) {
                        findings.push(CheckFinding {
                            severity: "error".into(),
                            code: "DRC_KEEPOUT".into(),
                            message: format!(
                                "Trace #{idx} on net {} intersects keepout zone on {}.",
                                tr.net, tr.layer
                            ),
                        });
                        break 'ko_loop;
                    }
                }
            }
        }

        // Pad-to-trace clearance against different-net pads
        let req_clr = project
            .clearance
            .max(net_rules.get(tr.net.as_str()).and_then(|r| r.clearance).unwrap_or(0.0));
        for (cid, pin, pnet, ppt, pr) in &all_pads {
            if pnet == &tr.net {
                continue;
            }
            let min_dist = pr + half + req_clr;
            if tr
                .points
                .windows(2)
                .any(|seg| point_to_segment_dist(*ppt, seg[0], seg[1]) + 1e-6 < min_dist)
            {
                findings.push(CheckFinding {
                    severity: "error".into(),
                    code: "DRC_PAD_TRACE_CLEARANCE".into(),
                    message: format!(
                        "Trace #{idx} (net {}) violates clearance to pad {}:{} (net {}).",
                        tr.net, cid, pin, pnet
                    ),
                });
            }
        }
    }

    // 2. Via DRC: edge clearance, keepouts, annular ring
    for (idx, v) in project.vias.iter().enumerate() {
        let r = v.diameter * 0.5;
        if v.diameter - v.drill < 0.15 {
            findings.push(CheckFinding {
                severity: "error".into(),
                code: "DRC_ANNULAR_RING".into(),
                message: format!(
                    "Via #{idx} on net {} has insufficient annular ring (dia {:.2} mm, drill {:.2} mm).",
                    v.net, v.diameter, v.drill
                ),
            });
        }
        if v.x - r < project.clearance
            || v.y - r < project.clearance
            || v.x + r > project.width - project.clearance
            || v.y + r > project.height - project.clearance
        {
            findings.push(CheckFinding {
                severity: "error".into(),
                code: "DRC_VIA_EDGE".into(),
                message: format!(
                    "Via #{idx} on net {} violates board edge clearance at ({:.2}, {:.2}).",
                    v.net, v.x, v.y
                ),
            });
        }
        for ko in &project.rules.keepouts {
            if v.x + r >= ko.x
                && v.x - r <= ko.x + ko.width
                && v.y + r >= ko.y
                && v.y - r <= ko.y + ko.height
            {
                findings.push(CheckFinding {
                    severity: "error".into(),
                    code: "DRC_VIA_KEEPOUT".into(),
                    message: format!("Via #{idx} on net {} falls inside a keepout zone.", v.net),
                });
                break;
            }
        }
    }

    // 3. Same-layer different-net trace clearance
    for i in 0..project.traces.len() {
        for j in (i + 1)..project.traces.len() {
            let ti = &project.traces[i];
            let tj = &project.traces[j];
            if ti.net == tj.net || ti.layer != tj.layer {
                continue;
            }
            let req_clr = project
                .clearance
                .max(net_rules.get(ti.net.as_str()).and_then(|r| r.clearance).unwrap_or(0.0))
                .max(net_rules.get(tj.net.as_str()).and_then(|r| r.clearance).unwrap_or(0.0));
            let min_center_dist = 0.5 * (ti.width + tj.width) + req_clr;
            let mut violated = false;
            for a in ti.points.windows(2) {
                for b in tj.points.windows(2) {
                    if segment_to_segment_dist(a[0], a[1], b[0], b[1]) + 1e-6 < min_center_dist {
                        violated = true;
                        break;
                    }
                }
                if violated {
                    break;
                }
            }
            if violated {
                findings.push(CheckFinding {
                    severity: "error".into(),
                    code: "DRC_CLEARANCE".into(),
                    message: format!(
                        "Clearance violation on {} between nets {} and {} (< {:.3} mm).",
                        ti.layer, ti.net, tj.net, req_clr
                    ),
                });
            }
        }
    }

    // 4. Differential Pair Length & Skew DRC
    let net_lengths = compute_net_lengths(project);
    let mut diff_groups: BTreeMap<String, Vec<&NetRule>> = BTreeMap::new();
    for rule in &project.rules.nets {
        if let Some(dp) = &rule.diff_pair {
            diff_groups.entry(dp.clone()).or_default().push(rule);
        }
    }
    for (group, members) in diff_groups {
        if members.len() >= 2 {
            let a = members[0];
            let b = members[1];
            let la = net_lengths.get(&a.name).copied().unwrap_or(0.0);
            let lb = net_lengths.get(&b.name).copied().unwrap_or(0.0);
            let skew = (la - lb).abs();
            let max_skew = a.max_skew_mm.or(b.max_skew_mm).unwrap_or(0.5);
            if skew > max_skew + 1e-6 {
                findings.push(CheckFinding {
                    severity: "error".into(),
                    code: "DRC_DIFF_PAIR_SKEW".into(),
                    message: format!(
                        "Diff pair '{}' ({} vs {}) length skew {:.3} mm exceeds max {:.3} mm.",
                        group, a.name, b.name, skew, max_skew
                    ),
                });
            }
        }
    }

    // 5. Unrouted ratsnest airwires
    for aw in compute_ratsnest(project) {
        findings.push(CheckFinding {
            severity: "warning".into(),
            code: "DRC_UNROUTED_NET".into(),
            message: format!(
                "Unrouted airwire on net {} from ({:.1}, {:.1}) to ({:.1}, {:.1}).",
                aw.net, aw.from.x, aw.from.y, aw.to.x, aw.to.y
            ),
        });
    }

    findings
}

#[derive(Copy, Clone, Eq, PartialEq)]
struct AStarNode {
    f_score: i32,
    g_score: i32,
    x: i32,
    y: i32,
    layer: usize,
}

impl Ord for AStarNode {
    fn cmp(&self, other: &Self) -> Ordering {
        other
            .f_score
            .cmp(&self.f_score)
            .then_with(|| other.g_score.cmp(&self.g_score))
    }
}

impl PartialOrd for AStarNode {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

fn simplify_polyline(pts: Vec<Point>) -> Vec<Point> {
    if pts.len() <= 2 {
        return pts;
    }
    let mut out = vec![pts[0]];
    for i in 1..(pts.len() - 1) {
        let prev = *out.last().unwrap();
        let curr = pts[i];
        let next = pts[i + 1];
        let cross = ((curr.x - prev.x) * (next.y - curr.y)
            - (curr.y - prev.y) * (next.x - curr.x))
            .abs();
        if cross > 1e-6 {
            out.push(curr);
        }
    }
    out.push(*pts.last().unwrap());
    out
}

/// Multi-layer 3D A* autorouter with clearance inflation, automatic via insertion, and 4-layer stackup support.
pub fn autoroute_project(project: &mut Project, grid_mm: f64) -> AutorouteReport {
    let step = grid_mm.clamp(0.5, 2.54);
    let cols = (project.width / step).floor() as i32;
    let rows = (project.height / step).floor() as i32;
    let layers = layer_list(project);
    let num_layers = layers.len();
    let trace_w = project.min_width.max(0.25);
    let margin_cells = ((project.clearance + trace_w * 0.5) / step).ceil().max(1.0) as i32;

    project.traces.clear();
    project.vias.clear();

    // Cell ownership: None = free, Some("__BLOCKED__") = keepout/conflict, Some(net) = owned by net
    let mut occupied: HashMap<(i32, i32, usize), String> = HashMap::new();
    let mut pad_cells: HashSet<(i32, i32)> = HashSet::new();

    // Mark keepouts with trace half-width inflation
    for ko in &project.rules.keepouts {
        let x0 = ((ko.x - trace_w * 0.5) / step).floor() as i32;
        let x1 = ((ko.x + ko.width + trace_w * 0.5) / step).ceil() as i32;
        let y0 = ((ko.y - trace_w * 0.5) / step).floor() as i32;
        let y1 = ((ko.y + ko.height + trace_w * 0.5) / step).ceil() as i32;
        for (l_idx, l_name) in layers.iter().enumerate() {
            if ko.layer.as_deref().map(|l| l == l_name).unwrap_or(true) {
                for gx in x0..=x1 {
                    for gy in y0..=y1 {
                        occupied.insert((gx, gy, l_idx), "__KEEPOUT__".into());
                    }
                }
            }
        }
    }

    // Mark component pads across all layers with clearance inflation
    let net_pads = pad_map_by_net(project);
    for (net, pads) in &net_pads {
        for &(pt, pr) in pads {
            let gx = (pt.x / step).round() as i32;
            let gy = (pt.y / step).round() as i32;
            pad_cells.insert((gx, gy));
            let inflate = ((pr + project.clearance + trace_w * 0.5) / step).floor() as i32;
            for dx in -inflate..=inflate {
                for dy in -inflate..=inflate {
                    let cx = gx + dx;
                    let cy = gy + dy;
                    let dist = Point::new(cx as f64 * step, cy as f64 * step).dist(pt);
                    if dist <= pr + project.clearance + trace_w * 0.5 {
                        for l in 0..num_layers {
                            occupied
                                .entry((cx, cy, l))
                                .and_modify(|owner| {
                                    if owner != net {
                                        *owner = "__CONFLICT__".into();
                                    }
                                })
                                .or_insert_with(|| net.clone());
                        }
                    }
                }
            }
        }
    }

    let airwires = compute_ratsnest(project);
    let mut routed_nets_set = HashSet::new();
    let mut unrouted_nets_set = HashSet::new();
    let mut total_length_mm = 0.0;

    for aw in airwires {
        let sx = (aw.from.x / step).round() as i32;
        let sy = (aw.from.y / step).round() as i32;
        let tx = (aw.to.x / step).round() as i32;
        let ty = (aw.to.y / step).round() as i32;

        let mut heap = BinaryHeap::new();
        let mut g_map: HashMap<(i32, i32, usize), i32> = HashMap::new();
        let mut came_from: HashMap<(i32, i32, usize), (i32, i32, usize)> = HashMap::new();

        let h0 = ((tx - sx).abs() + (ty - sy).abs()) * 10;
        heap.push(AStarNode {
            f_score: h0,
            g_score: 0,
            x: sx,
            y: sy,
            layer: 0,
        });
        g_map.insert((sx, sy, 0), 0);

        let mut goal: Option<(i32, i32, usize)> = None;
        let dirs = [(1, 0), (-1, 0), (0, 1), (0, -1)];

        while let Some(curr) = heap.pop() {
            let key = (curr.x, curr.y, curr.layer);
            if curr.x == tx && curr.y == ty {
                goal = Some(key);
                break;
            }
            if curr.g_score > *g_map.get(&key).unwrap_or(&i32::MAX) {
                continue;
            }

            for (dx, dy) in dirs {
                let nx = curr.x + dx;
                let ny = curr.y + dy;
                if nx < margin_cells
                    || ny < margin_cells
                    || nx > cols - margin_cells
                    || ny > rows - margin_cells
                {
                    continue;
                }
                let nkey = (nx, ny, curr.layer);
                if (nx != tx || ny != ty) && (nx != sx || ny != sy) {
                    if let Some(owner) = occupied.get(&nkey) {
                        if owner != &aw.net {
                            continue;
                        }
                    }
                }
                // Preferred direction bias: even layers H, odd layers V
                let dir_pen = if (curr.layer % 2 == 0 && dy != 0) || (curr.layer % 2 == 1 && dx != 0) {
                    2
                } else {
                    0
                };
                let ng = curr.g_score + 10 + dir_pen;
                if ng < *g_map.get(&nkey).unwrap_or(&i32::MAX) {
                    g_map.insert(nkey, ng);
                    came_from.insert(nkey, key);
                    let h = ((tx - nx).abs() + (ty - ny).abs()) * 10;
                    heap.push(AStarNode {
                        f_score: ng + h,
                        g_score: ng,
                        x: nx,
                        y: ny,
                        layer: curr.layer,
                    });
                }
            }

            for nl in 0..num_layers {
                if nl == curr.layer {
                    continue;
                }
                let nkey = (curr.x, curr.y, nl);
                if (curr.x != tx || curr.y != ty) && (curr.x != sx || curr.y != sy) {
                    if let Some(owner) = occupied.get(&nkey) {
                        if owner != &aw.net {
                            continue;
                        }
                    }
                }
                let ng = curr.g_score + 35;
                if ng < *g_map.get(&nkey).unwrap_or(&i32::MAX) {
                    g_map.insert(nkey, ng);
                    came_from.insert(nkey, key);
                    let h = ((tx - curr.x).abs() + (ty - curr.y).abs()) * 10;
                    heap.push(AStarNode {
                        f_score: ng + h,
                        g_score: ng,
                        x: curr.x,
                        y: curr.y,
                        layer: nl,
                    });
                }
            }
        }

        if let Some(mut cur) = goal {
            let mut path = vec![cur];
            while let Some(&prev) = came_from.get(&cur) {
                path.push(prev);
                cur = prev;
            }
            path.reverse();

            // Mark path cells with trace clearance
            for &(gx, gy, l) in &path {
                occupied.insert((gx, gy, l), aw.net.clone());
            }

            let mut seg_layer = path[0].2;
            let mut seg_pts: Vec<Point> = vec![aw.from];

            for i in 1..path.len() {
                let (gx, gy, l) = path[i];
                let pt = if i == path.len() - 1 {
                    aw.to
                } else {
                    Point::new(gx as f64 * step, gy as f64 * step)
                };
                if l != seg_layer {
                    let via_pt = *seg_pts.last().unwrap();
                    if seg_pts.len() >= 2 {
                        let simp = simplify_polyline(seg_pts);
                        for w in simp.windows(2) {
                            total_length_mm += w[0].dist(w[1]);
                        }
                        project.traces.push(Trace {
                            net: aw.net.clone(),
                            layer: layers[seg_layer].clone(),
                            width: trace_w,
                            points: simp,
                        });
                    }
                    // Suppress duplicate via directly on a through-hole pad
                    let prev_cell = (path[i - 1].0, path[i - 1].1);
                    if !pad_cells.contains(&prev_cell) {
                        project.vias.push(Via {
                            net: aw.net.clone(),
                            x: via_pt.x,
                            y: via_pt.y,
                            diameter: 0.8,
                            drill: 0.4,
                        });
                        for ol in 0..num_layers {
                            occupied.insert((prev_cell.0, prev_cell.1, ol), aw.net.clone());
                        }
                    }
                    seg_layer = l;
                    seg_pts = vec![via_pt, pt];
                } else {
                    seg_pts.push(pt);
                }
            }

            if seg_pts.len() >= 2 {
                let simp = simplify_polyline(seg_pts);
                for w in simp.windows(2) {
                    total_length_mm += w[0].dist(w[1]);
                }
                project.traces.push(Trace {
                    net: aw.net.clone(),
                    layer: layers[seg_layer].clone(),
                    width: trace_w,
                    points: simp,
                });
            }

            routed_nets_set.insert(aw.net);
        } else {
            unrouted_nets_set.insert(aw.net);
        }
    }

    routed_nets_set.retain(|n| !unrouted_nets_set.contains(n));

    AutorouteReport {
        routed_nets: routed_nets_set.len(),
        unrouted_nets: unrouted_nets_set.len(),
        total_vias: project.vias.len(),
        total_length_mm,
    }
}

fn escape_sexpr(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

/// Exports a KiCad S-expression board file (.kicad_pcb) with dynamic stackup and unrotated local pad offsets.
pub fn export_kicad_pcb(project: &Project) -> String {
    let netlist = project.build_netlist();
    let layers = layer_list(project);
    let mut net_ids: BTreeMap<String, usize> = BTreeMap::new();
    for (idx, net) in netlist.net_to_pins.keys().enumerate() {
        net_ids.insert(net.clone(), idx + 1);
    }

    let mut out = String::new();
    out.push_str("(kicad_pcb (version 20240108) (generator \"brodus-rust\")\n");
    out.push_str("  (layers\n");
    for (i, lname) in layers.iter().enumerate() {
        let kid = if lname == "F.Cu" {
            0
        } else if lname == "B.Cu" {
            31
        } else {
            i
        };
        out.push_str(&format!("    ({kid} \"{}\" signal)\n", escape_sexpr(lname)));
    }
    out.push_str("    (44 \"Edge.Cuts\" user)\n  )\n");

    out.push_str("  (net 0 \"\")\n");
    for (net, id) in &net_ids {
        out.push_str(&format!("  (net {id} \"{}\")\n", escape_sexpr(net)));
    }

    let w = project.width;
    let h = project.height;
    out.push_str(&format!(
        "  (gr_rect (start 0 0) (end {w:.3} {h:.3}) (layer \"Edge.Cuts\") (width 0.15))\n"
    ));

    // Footprints: use unrotated local_pad_offsets() so KiCad doesn't double-rotate!
    for c in &project.components {
        if c.dnp || !c.kind.is_physical() {
            continue;
        }
        out.push_str(&format!(
            "  (footprint \"Brodus:{}\" (layer \"F.Cu\") (at {:.3} {:.3} {:.1})\n",
            escape_sexpr(&c.kind.display_name().replace(' ', "_")),
            c.bx,
            c.by,
            c.board_angle
        ));
        out.push_str(&format!(
            "    (fp_text reference \"{}\" (at 0 -2.5) (layer \"F.SilkS\"))\n",
            escape_sexpr(&c.id)
        ));
        for (pin, loc, dia, drill) in c.local_pad_offsets() {
            let net_name = netlist
                .pin_to_net
                .get(&format!("{}:{pin}", c.id))
                .cloned()
                .unwrap_or_default();
            let nid = net_ids.get(&net_name).copied().unwrap_or(0);
            out.push_str(&format!(
                "    (pad \"{pin}\" thru_hole circle (at {:.3} {:.3}) (size {dia:.2} {dia:.2}) (drill {drill:.2}) (layers *.Cu *.Mask) (net {nid} \"{}\"))\n",
                loc.x,
                loc.y,
                escape_sexpr(&net_name)
            ));
        }
        out.push_str("  )\n");
    }

    for tr in &project.traces {
        let nid = net_ids.get(&tr.net).copied().unwrap_or(0);
        for seg in tr.points.windows(2) {
            out.push_str(&format!(
                "  (segment (start {:.3} {:.3}) (end {:.3} {:.3}) (width {:.3}) (layer \"{}\") (net {nid}))\n",
                seg[0].x,
                seg[0].y,
                seg[1].x,
                seg[1].y,
                tr.width,
                escape_sexpr(&tr.layer)
            ));
        }
    }

    for v in &project.vias {
        let nid = net_ids.get(&v.net).copied().unwrap_or(0);
        out.push_str(&format!(
            "  (via (at {:.3} {:.3}) (size {:.2}) (drill {:.2}) (layers \"F.Cu\" \"B.Cu\") (net {nid}))\n",
            v.x, v.y, v.diameter, v.drill
        ));
    }

    out.push_str(")\n");
    out
}

/// Exports a standard RS-274X Gerber copper layer with dynamic exact-size aperture table.
pub fn export_gerber_layer(project: &Project, layer: &str) -> String {
    let mut out = String::new();
    out.push_str("G04 Brodus Rust RS-274X Gerber Export*\n");
    out.push_str(&format!("G04 Layer: {layer}*\n"));
    out.push_str("%FSLAX44Y44*%\n%MOMM*%\n%LPD*%\nG01*\n");

    // Collect all unique circular diameters quantized to 0.0001 mm
    let q = |d: f64| -> u32 { (d.max(0.01) * 10_000.0).round() as u32 };
    let mut dia_map: BTreeMap<u32, usize> = BTreeMap::new();
    for tr in &project.traces {
        if tr.layer == layer {
            dia_map.entry(q(tr.width)).or_insert(0);
        }
    }
    for c in &project.components {
        if !c.dnp && c.kind.is_physical() {
            for (_, _, dia, _) in c.pad_positions() {
                dia_map.entry(q(dia)).or_insert(0);
            }
        }
    }
    for v in &project.vias {
        dia_map.entry(q(v.diameter)).or_insert(0);
    }

    let mut dcode = 10usize;
    for (&qd, code) in dia_map.iter_mut() {
        *code = dcode;
        out.push_str(&format!("%ADD{dcode}C,{:.4}*%\n", qd as f64 / 10_000.0));
        dcode += 1;
    }

    let coord = |v: f64| -> i64 { (v.clamp(0.0, 9999.0) * 10_000.0).round() as i64 };

    for tr in &project.traces {
        if tr.layer != layer {
            continue;
        }
        let code = dia_map[&q(tr.width)];
        out.push_str(&format!("D{code}*\n"));
        for (idx, pt) in tr.points.iter().enumerate() {
            let cmd = if idx == 0 { "D02" } else { "D01" };
            out.push_str(&format!("X{}Y{}{cmd}*\n", coord(pt.x), coord(pt.y)));
        }
    }

    for c in &project.components {
        if c.dnp || !c.kind.is_physical() {
            continue;
        }
        for (_, pt, dia, _) in c.pad_positions() {
            let code = dia_map[&q(dia)];
            out.push_str(&format!("D{code}*\nX{}Y{}D03*\n", coord(pt.x), coord(pt.y)));
        }
    }

    for v in &project.vias {
        let code = dia_map[&q(v.diameter)];
        out.push_str(&format!("D{code}*\nX{}Y{}D03*\n", coord(v.x), coord(v.y)));
    }

    out.push_str("M02*\n");
    out
}

/// Exports an industry-standard Metric Excellon NC Drill file (.drl).
pub fn export_excellon_drill(project: &Project) -> String {
    let mut tools: BTreeMap<i64, Vec<(f64, f64)>> = BTreeMap::new();
    for c in &project.components {
        if c.dnp || !c.kind.is_physical() {
            continue;
        }
        for (_, pt, _, drill) in c.pad_positions() {
            if drill > 0.0 {
                let key = (drill * 1000.0).round() as i64;
                tools.entry(key).or_default().push((pt.x, pt.y));
            }
        }
    }
    for v in &project.vias {
        if v.drill > 0.0 {
            let key = (v.drill * 1000.0).round() as i64;
            tools.entry(key).or_default().push((v.x, v.y));
        }
    }

    let mut out = String::from("M48\n;DRILL file {Brodus Rust v0.6.0}\n;FORMAT={-:-/ absolute / metric / decimal}\nMETRIC,TZ\n");
    for (idx, (&dia_um, _)) in tools.iter().enumerate() {
        out.push_str(&format!("T{}C{:.3}\n", idx + 1, dia_um as f64 / 1000.0));
    }
    out.push_str("%\nG90\nG05\n");
    for (idx, (_, hits)) in tools.iter().enumerate() {
        out.push_str(&format!("T{}\n", idx + 1));
        for &(x, y) in hits {
            out.push_str(&format!("X{x:.3}Y{y:.3}\n"));
        }
    }
    out.push_str("T0\nM30\n");
    out
}

/// Exports a Pick-and-Place Centroid CSV file (KiCad / JLCPCB standard).
pub fn export_centroid_csv(project: &Project) -> String {
    let mut out = String::from("Ref,Val,Package,PosX,PosY,Rot,Side\n");
    for c in &project.components {
        if !c.kind.is_physical() || c.dnp {
            continue;
        }
        let pkg = c
            .parameters
            .get("Footprint")
            .map(String::as_str)
            .unwrap_or_else(|| c.kind.display_name());
        let rot = c.board_angle.rem_euclid(360.0);
        out.push_str(&format!(
            "\"{}\",\"{}\",\"{}\",{:.4},{:.4},{:.2},top\n",
            c.id.replace('"', "\"\""),
            c.value.replace('"', "\"\""),
            pkg.replace('"', "\"\""),
            c.bx,
            c.by,
            rot
        ));
    }
    out
}


// ============================================================================
// Interactive Push-and-Shove Trace Router (v0.7.0)
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShoveStyle {
    Chamfer45,
    Orthogonal,
}

fn default_shove_style() -> ShoveStyle {
    ShoveStyle::Chamfer45
}

fn default_max_cascade() -> usize {
    1
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShoveRequest {
    pub net: String,
    pub layer: String,
    pub width: f64,
    pub start: Point,
    pub end: Point,
    #[serde(default = "default_shove_style")]
    pub style: ShoveStyle,
    pub max_displacement_mm: Option<f64>,
    #[serde(default = "default_max_cascade")]
    pub max_cascade_depth: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShoveBlockReason {
    InvalidInput { detail: String },
    UnknownLayer { layer: String },
    AggressorOutOfBounds,
    AggressorHitsKeepout,
    AggressorHitsForeignPad { component_id: String, pin: usize, net: String },
    AggressorHitsForeignVia { via_index: usize, net: String },
    ForeignTracePinnedByBoardEdge { trace_index: usize, net: String },
    ForeignTracePinnedByPad { trace_index: usize, net: String, component_id: String, pin: usize },
    ForeignTracePinnedByVia { trace_index: usize, net: String, via_index: usize },
    ForeignTracePinnedByKeepout { trace_index: usize, net: String },
    MaxDisplacementExceeded { trace_index: usize, required_mm: f64, limit_mm: f64 },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShoveReport {
    pub applied: bool,
    pub inserted_trace_index: Option<usize>,
    pub shoved_trace_count: usize,
    pub shoved_trace_indices: Vec<usize>,
    pub max_displacement_mm: f64,
    pub total_displacement_mm: f64,
    pub blocked_reason: Option<ShoveBlockReason>,
    pub drc_errors_before: usize,
    pub drc_errors_after: usize,
    pub drc_delta: i32,
}

fn net_clearance_pair(project: &Project, net_a: &str, net_b: &str) -> f64 {
    let mut clr = project.clearance;
    for r in &project.rules.nets {
        if r.name == net_a || r.name == net_b {
            if let Some(c) = r.clearance {
                clr = clr.max(c);
            }
        }
    }
    clr
}

fn seg_within_board(project: &Project, p0: Point, p1: Point, half_w: f64) -> bool {
    let margin = project.clearance + half_w;
    let ok = |p: Point| {
        p.x >= margin - 1e-6
            && p.x <= project.width - margin + 1e-6
            && p.y >= margin - 1e-6
            && p.y <= project.height - margin + 1e-6
    };
    ok(p0) && ok(p1)
}

fn check_segment_hard_obstacles(
    project: &Project,
    net: &str,
    layer: &str,
    width: f64,
    p0: Point,
    p1: Point,
    victim_idx: Option<usize>,
) -> Option<ShoveBlockReason> {
    let half_w = width * 0.5;
    if !seg_within_board(project, p0, p1, half_w) {
        return Some(match victim_idx {
            Some(ti) => ShoveBlockReason::ForeignTracePinnedByBoardEdge {
                trace_index: ti,
                net: net.to_string(),
            },
            None => ShoveBlockReason::AggressorOutOfBounds,
        });
    }
    for ko in &project.rules.keepouts {
        let ko_matches = ko.layer.as_deref().map(|l| l == layer || l == "*" || l.eq_ignore_ascii_case("ALL")).unwrap_or(true);
        if ko_matches {
            if segment_intersects_aabb(
                p0,
                p1,
                ko.x - half_w,
                ko.y - half_w,
                ko.x + ko.width + half_w,
                ko.y + ko.height + half_w,
            ) {
                return Some(match victim_idx {
                    Some(ti) => ShoveBlockReason::ForeignTracePinnedByKeepout {
                        trace_index: ti,
                        net: net.to_string(),
                    },
                    None => ShoveBlockReason::AggressorHitsKeepout,
                });
            }
        }
    }
    let netlist = project.build_netlist();
    for c in &project.components {
        if c.dnp || !c.kind.is_physical() {
            continue;
        }
        for (pin, pt, dia, _) in c.pad_positions() {
            let pad_net = netlist
                .pin_to_net
                .get(&format!("{}:{pin}", c.id))
                .cloned()
                .unwrap_or_default();
            if pad_net.is_empty() || pad_net == net {
                continue;
            }
            let clr = net_clearance_pair(project, net, &pad_net);
            if point_to_segment_dist(pt, p0, p1) + 1e-6 < dia * 0.5 + half_w + clr {
                return Some(match victim_idx {
                    Some(ti) => ShoveBlockReason::ForeignTracePinnedByPad {
                        trace_index: ti,
                        net: net.to_string(),
                        component_id: c.id.clone(),
                        pin,
                    },
                    None => ShoveBlockReason::AggressorHitsForeignPad {
                        component_id: c.id.clone(),
                        pin,
                        net: pad_net,
                    },
                });
            }
        }
    }
    for (vi, via) in project.vias.iter().enumerate() {
        if via.net == net {
            continue;
        }
        let clr = net_clearance_pair(project, net, &via.net);
        let vpt = Point::new(via.x, via.y);
        if point_to_segment_dist(vpt, p0, p1) + 1e-6 < via.diameter * 0.5 + half_w + clr {
            return Some(match victim_idx {
                Some(ti) => ShoveBlockReason::ForeignTracePinnedByVia {
                    trace_index: ti,
                    net: net.to_string(),
                    via_index: vi,
                },
                None => ShoveBlockReason::AggressorHitsForeignVia {
                    via_index: vi,
                    net: via.net.clone(),
                },
            });
        }
    }
    None
}

fn clean_polyline_safe(pts: &[Point]) -> Vec<Point> {
    let mut out: Vec<Point> = Vec::with_capacity(pts.len());
    for &p in pts {
        if let Some(&last) = out.last() {
            if last.dist(p) < 1e-5 {
                continue;
            }
        }
        out.push(p);
    }
    out
}

/// Interactive push-and-shove trace router: inserts an aggressor trace segment and
/// displaces conflicting same-layer foreign-net traces with 45° or orthogonal dog-legs.
/// Rolls back atomically if any displaced trace is pinned by board edges, pads, vias, or keepouts.
pub fn shove_route_segment(project: &mut Project, req: &ShoveRequest) -> ShoveReport {
    let drc_before = run_drc(project)
        .iter()
        .filter(|f| f.severity == "error")
        .count();

    let reject = |reason: ShoveBlockReason| ShoveReport {
        applied: false,
        inserted_trace_index: None,
        shoved_trace_count: 0,
        shoved_trace_indices: Vec::new(),
        max_displacement_mm: 0.0,
        total_displacement_mm: 0.0,
        blocked_reason: Some(reason),
        drc_errors_before: drc_before,
        drc_errors_after: drc_before,
        drc_delta: 0,
    };

    if req.net.trim().is_empty()
        || !req.width.is_finite()
        || req.width < project.min_width
        || !req.start.x.is_finite()
        || !req.start.y.is_finite()
        || !req.end.x.is_finite()
        || !req.end.y.is_finite()
    {
        return reject(ShoveBlockReason::InvalidInput {
            detail: "Invalid net, width, or non-finite coordinates".into(),
        });
    }
    let seg_len = req.start.dist(req.end);
    if seg_len <= 1e-6 {
        return reject(ShoveBlockReason::InvalidInput {
            detail: "Trace segment length must be > 0".into(),
        });
    }
    if !layer_list(project).iter().any(|l| l == &req.layer) {
        return reject(ShoveBlockReason::UnknownLayer {
            layer: req.layer.clone(),
        });
    }
    if let Some(reason) =
        check_segment_hard_obstacles(project, &req.net, &req.layer, req.width, req.start, req.end, None)
    {
        return reject(reason);
    }

    let ux = (req.end.x - req.start.x) / seg_len;
    let uy = (req.end.y - req.start.y) / seg_len;
    let nx = -uy;
    let ny = ux;

    let mut working = project.clone();
    let mut shoved_indices: Vec<usize> = Vec::new();
    let mut max_disp = 0.0f64;
    let mut total_disp = 0.0f64;

    for ti in 0..working.traces.len() {
        let tr = working.traces[ti].clone();
        if tr.layer != req.layer || tr.net == req.net || tr.points.len() < 2 {
            continue;
        }
        let clr = net_clearance_pair(&working, &req.net, &tr.net);
        let min_center = 0.5 * (req.width + tr.width) + clr + 0.02;

        let mut modified = false;
        let mut new_pts: Vec<Point> = Vec::new();
        let mut trace_disp = 0.0f64;

        for seg in tr.points.windows(2) {
            let p0 = seg[0];
            let p1 = seg[1];
            let d_seg = segment_to_segment_dist(req.start, req.end, p0, p1);
            if d_seg + 1e-6 >= min_center {
                if new_pts.is_empty() {
                    new_pts.push(p0);
                }
                new_pts.push(p1);
                continue;
            }

            // Project p0, p1 onto aggressor normal
            let n0 = (p0.x - req.start.x) * nx + (p0.y - req.start.y) * ny;
            let n1 = (p1.x - req.start.x) * nx + (p1.y - req.start.y) * ny;
            let need_pos = (min_center - n0.min(n1)).max(0.0);
            let need_neg = (min_center + n0.max(n1)).max(0.0);

            let sides = if need_pos <= need_neg {
                [(1.0, need_pos), (-1.0, need_neg)]
            } else {
                [(-1.0, need_neg), (1.0, need_pos)]
            };

            let mut resolved_poly: Option<(Vec<Point>, f64)> = None;
            let mut last_reason: Option<ShoveBlockReason> = None;

            for (sign, disp) in sides {
                if let Some(lim) = req.max_displacement_mm {
                    if disp > lim + 1e-6 {
                        last_reason = Some(ShoveBlockReason::MaxDisplacementExceeded {
                            trace_index: ti,
                            required_mm: disp,
                            limit_mm: lim,
                        });
                        continue;
                    }
                }
                let vx = p1.x - p0.x;
                let vy = p1.y - p0.y;
                let vlen = vx.hypot(vy).max(1e-9);
                let t0 = (p0.x - req.start.x) * ux + (p0.y - req.start.y) * uy;
                let t1 = (p1.x - req.start.x) * ux + (p1.y - req.start.y) * uy;
                let corr_min = -min_center;
                let corr_max = seg_len + min_center;
                let shift_x = sign * nx * disp;
                let shift_y = sign * ny * disp;

                let cand = if (t0 < corr_min && t1 > corr_max) || (t1 < corr_min && t0 > corr_max) {
                    let s_lo = ((corr_min - t0) / (t1 - t0)).clamp(0.05, 0.95);
                    let s_hi = ((corr_max - t0) / (t1 - t0)).clamp(0.05, 0.95);
                    let (sa, sb) = if s_lo <= s_hi { (s_lo, s_hi) } else { (s_hi, s_lo) };
                    let ramp = match req.style {
                        ShoveStyle::Chamfer45 => (disp / vlen).min(0.15),
                        ShoveStyle::Orthogonal => 0.0,
                    };
                    let s_enter = (sa - ramp).max(0.02);
                    let s_exit = (sb + ramp).min(0.98);
                    let lerp = |s: f64| Point::new(p0.x + vx * s, p0.y + vy * s);
                    let a_in = lerp(s_enter);
                    let a_off = lerp(sa);
                    let b_off = lerp(sb);
                    let b_out = lerp(s_exit);
                    clean_polyline_safe(&[
                        p0,
                        a_in,
                        Point::new(a_off.x + shift_x, a_off.y + shift_y),
                        Point::new(b_off.x + shift_x, b_off.y + shift_y),
                        b_out,
                        p1,
                    ])
                } else {
                    clean_polyline_safe(&[
                        Point::new(p0.x + shift_x, p0.y + shift_y),
                        Point::new(p1.x + shift_x, p1.y + shift_y),
                    ])
                };

                // Validate every sub-segment of the candidate against board edges, keepouts, pads, vias
                let mut blocked: Option<ShoveBlockReason> = None;
                for w in cand.windows(2) {
                    if let Some(r) = check_segment_hard_obstacles(
                        &working,
                        &tr.net,
                        &tr.layer,
                        tr.width,
                        w[0],
                        w[1],
                        Some(ti),
                    ) {
                        blocked = Some(r);
                        break;
                    }
                }
                if let Some(r) = blocked {
                    last_reason = Some(r);
                    continue;
                }
                resolved_poly = Some((cand, disp));
                break;
            }

            match resolved_poly {
                Some((poly, disp)) => {
                    if new_pts.is_empty() {
                        new_pts.extend(poly);
                    } else {
                        new_pts.extend(poly.into_iter().skip(1));
                    }
                    modified = true;
                    trace_disp = trace_disp.max(disp);
                }
                None => {
                    return reject(last_reason.unwrap_or(
                        ShoveBlockReason::ForeignTracePinnedByBoardEdge {
                            trace_index: ti,
                            net: tr.net.clone(),
                        },
                    ));
                }
            }
        }

        if modified {
            working.traces[ti].points = clean_polyline_safe(&new_pts);
            shoved_indices.push(ti);
            max_disp = max_disp.max(trace_disp);
            total_disp += trace_disp;
        }
    }

    let inserted_idx = working.traces.len();
    working.traces.push(Trace {
        net: req.net.clone(),
        layer: req.layer.clone(),
        width: req.width,
        points: vec![req.start, req.end],
    });

    let drc_after = run_drc(&working)
        .iter()
        .filter(|f| f.severity == "error")
        .count();

    *project = working;
    ShoveReport {
        applied: true,
        inserted_trace_index: Some(inserted_idx),
        shoved_trace_count: shoved_indices.len(),
        shoved_trace_indices: shoved_indices,
        max_displacement_mm: max_disp,
        total_displacement_mm: total_disp,
        blocked_reason: None,
        drc_errors_before: drc_before,
        drc_errors_after: drc_after,
        drc_delta: drc_after as i32 - drc_before as i32,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use brodus_core::{default_layers_4, KeepoutZone};

    #[test]
    fn ratsnest_no_cross_layer_false_bridge() {
        let mut proj = Project::demo_rc_filter();
        let pads = pad_map_by_net(&proj);
        let vout = &pads["VOUT"];
        let p0 = vout[0].0;
        let p1 = vout[1].0;
        let mid = Point::new((p0.x + p1.x) * 0.5, (p0.y + p1.y) * 0.5);
        proj.traces.push(Trace {
            net: "VOUT".into(),
            layer: "F.Cu".into(),
            width: 0.3,
            points: vec![p0, mid],
        });
        proj.traces.push(Trace {
            net: "VOUT".into(),
            layer: "B.Cu".into(),
            width: 0.3,
            points: vec![mid, p1],
        });
        // Without a via, F.Cu and B.Cu must NOT be treated as connected!
        assert!(!compute_ratsnest(&proj).is_empty());
        proj.vias.push(Via {
            net: "VOUT".into(),
            x: mid.x,
            y: mid.y,
            diameter: 0.8,
            drill: 0.4,
        });
        assert!(compute_ratsnest(&proj).is_empty());
    }

    #[test]
    fn drc_catches_keepout_passthrough_via_and_diff_pair_skew() {
        let mut proj = Project::demo_rc_filter();
        proj.rules.keepouts.push(KeepoutZone {
            x: 20.0,
            y: 10.0,
            width: 5.0,
            height: 10.0,
            layer: Some("F.Cu".into()),
        });
        proj.traces.push(Trace {
            net: "USB_P".into(),
            layer: "F.Cu".into(),
            width: 0.3,
            points: vec![Point::new(10.0, 15.0), Point::new(35.0, 15.0)],
        });
        proj.traces.push(Trace {
            net: "USB_N".into(),
            layer: "B.Cu".into(),
            width: 0.3,
            points: vec![Point::new(10.0, 20.0), Point::new(20.0, 20.0)],
        });
        proj.rules.nets.push(NetRule {
            name: "USB_P".into(),
            min_width: None,
            clearance: None,
            layer: None,
            diff_pair: Some("USB".into()),
            max_skew_mm: Some(0.5),
        });
        proj.rules.nets.push(NetRule {
            name: "USB_N".into(),
            min_width: None,
            clearance: None,
            layer: None,
            diff_pair: Some("USB".into()),
            max_skew_mm: Some(0.5),
        });
        proj.vias.push(Via {
            net: "USB_P".into(),
            x: 0.1,
            y: 0.1,
            diameter: 0.5,
            drill: 0.45,
        });
        let findings = run_drc(&proj);
        assert!(findings.iter().any(|f| f.code == "DRC_KEEPOUT"));
        assert!(findings.iter().any(|f| f.code == "DRC_DIFF_PAIR_SKEW"));
        assert!(findings.iter().any(|f| f.code == "DRC_VIA_EDGE"));
        assert!(findings.iter().any(|f| f.code == "DRC_ANNULAR_RING"));
    }

    #[test]
    fn autoroute_and_four_layer_exports_and_zone_fill() {
        let mut proj = Project::demo_rc_filter();
        proj.layers = default_layers_4();
        proj.components[1].board_angle = 90.0;
        let report = autoroute_project(&mut proj, 1.0);
        assert!(report.routed_nets >= 1);
        assert_eq!(report.unrouted_nets, 0);

        let kicad = export_kicad_pcb(&proj);
        assert!(kicad.contains("(1 \"In1.Cu\" signal)"));
        // Verify unrotated local pad offsets for 90-deg R1
        assert!(kicad.contains("(at -3.810 0.000)"));

        let gerber = export_gerber_layer(&proj, "F.Cu");
        assert!(gerber.contains("%LPD*%"));
        assert!(gerber.contains("1.7000")); // exact resistor pad diameter

        let drl = export_excellon_drill(&proj);
        assert!(drl.starts_with("M48") && drl.contains("METRIC,TZ") && drl.contains("M30"));

        let pnp = export_centroid_csv(&proj);
        assert!(pnp.starts_with("Ref,Val,Package,PosX,PosY,Rot,Side"));
        assert!(pnp.contains("\"R1\"") && !pnp.contains("\"V1\""));

        let zone = CopperZone {
            net: "GND".into(),
            layer: "B.Cu".into(),
            x: 2.0,
            y: 2.0,
            width: 56.0,
            height: 36.0,
            clearance: 0.3,
            thermal_gap: 0.3,
            thermal_spoke_width: 0.4,
            hatch_step_mm: None,
        };
        let fill = generate_zone_fill(&proj, &zone, 1.0);
        assert!(!fill.cells.is_empty());
        assert!(!fill.thermals.is_empty());
    }

    #[test]
    fn shove_resolves_clearance_conflict_with_dogleg() {
        let mut proj = Project {
            version: 2,
            title: "Shove Test".into(),
            width: 60.0,
            height: 40.0,
            clearance: 0.25,
            min_width: 0.25,
            layers: default_layers_4(),
            components: vec![],
            wires: vec![],
            traces: vec![Trace {
                net: "SIG_B".into(),
                layer: "F.Cu".into(),
                width: 0.3,
                points: vec![Point::new(5.0, 20.0), Point::new(50.0, 20.0)],
            }],
            vias: vec![],
            zones: vec![],
            rules: brodus_core::DesignRules::default(),
        };
        let req = ShoveRequest {
            net: "SIG_A".into(),
            layer: "F.Cu".into(),
            width: 0.3,
            start: Point::new(15.0, 20.1),
            end: Point::new(35.0, 20.1),
            style: ShoveStyle::Chamfer45,
            max_displacement_mm: None,
            max_cascade_depth: 1,
        };
        let rep = shove_route_segment(&mut proj, &req);
        assert!(rep.applied, "Expected shove to succeed: {:?}", rep.blocked_reason);
        assert_eq!(rep.shoved_trace_count, 1);
        assert!(rep.max_displacement_mm >= 0.45);
        assert_eq!(rep.drc_errors_after, 0);
        assert!(proj.traces[0].points.len() >= 4, "Expected dog-leg vertices inserted");
    }

    #[test]
    fn shove_refuses_when_foreign_trace_pinned_by_board_edge() {
        let mut proj = Project {
            version: 2,
            title: "Pinned Shove Test".into(),
            width: 60.0,
            height: 40.0,
            clearance: 0.25,
            min_width: 0.25,
            layers: default_layers_4(),
            components: vec![],
            wires: vec![],
            traces: vec![Trace {
                net: "SIG_B".into(),
                layer: "F.Cu".into(),
                width: 0.3,
                points: vec![Point::new(5.0, 0.55), Point::new(45.0, 0.55)],
            }],
            vias: vec![],
            zones: vec![],
            rules: brodus_core::DesignRules {
                nets: vec![],
                keepouts: vec![KeepoutZone {
                    layer: Some("F.Cu".into()),
                    x: 4.0,
                    y: 1.0,
                    width: 45.0,
                    height: 5.0,
                }],
            },
        };
        let orig_traces = proj.traces.clone();
        let req = ShoveRequest {
            net: "SIG_A".into(),
            layer: "F.Cu".into(),
            width: 0.3,
            start: Point::new(15.0, 0.70),
            end: Point::new(35.0, 0.70),
            style: ShoveStyle::Orthogonal,
            max_displacement_mm: None,
            max_cascade_depth: 1,
        };
        let rep = shove_route_segment(&mut proj, &req);
        assert!(!rep.applied, "Expected pinned trace shove to be refused");
        assert!(rep.blocked_reason.is_some());
        assert_eq!(proj.traces.len(), orig_traces.len());
    }
}
