use std::{cell::RefCell, rc::Rc, sync::Arc};

use gpui::{
    AnyElement, App, AvailableSpace, Bounds, Element, ElementId, GlobalElementId,
    InspectorElementId, IntoElement, LayoutId, Pixels, Size, Style, Window, px, size,
};

use super::{
    document::{NodeRenderOptions, flow_position},
    node::{BlockNode, NodeContext},
};

/// Below this a document costs too little for skipping blocks to pay.
pub(super) const MIN_BLOCKS: usize = 8;
/// A block laid out alone can round apart from its place in the column.
const DRIFT: Pixels = px(1.);
/// A block that keeps missing its place would flip the column between both
/// layouts every frame, so after this many misses it stops skipping.
const MAX_DRIFTS: u32 = 3;

/// `whole.width` comes from post-layout pixel-snapped bounds, while Taffy's
/// measure closure receives the unsnapped width; for a fixed layout they can
/// differ by strictly less than 1 device pixel (`round(x + w) - round(x)` vs `w`).
/// Evaluated in `f64` with ULP margin so an exact ±1 dp resize on fractional scales
/// (e.g. 1.25x, 1.5x, 1.75x, 3.0x) is never swallowed by `f32` rounding, and scales
/// below 1.0x keep their true device-pixel step.
fn same_snapped_width(measured: Pixels, whole: Pixels, scale_factor: f32) -> bool {
    if scale_factor <= 0.0 {
        return measured == whole;
    }
    let diff_dp = (f64::from(f32::from(measured)) - f64::from(f32::from(whole))).abs()
        * f64::from(scale_factor);
    let whole_dp = (f64::from(f32::from(whole)) * f64::from(scale_factor))
        .abs()
        .max(1.0);
    let tol = whole_dp * f64::from(f32::EPSILON) * 2.0;
    diff_dp < 1.0 - tol
}

/// Keeps an already device-pixel-snapped length from bumping by +1 dp when
/// GPUI passes a custom-measured leaf size through `ceil_to_device_pixel`
/// (e.g. `(n / 1.2) * 1.2` or `(n / 1.75) * 1.75` rounding up by 1 ULP in `f32`).
fn exact_for_ceil(length: Pixels, scale_factor: f32) -> Pixels {
    let raw = f32::from(length);
    if raw <= 0.0 || scale_factor <= 0.0 {
        return length;
    }
    let target = (raw * scale_factor).round();
    if (raw * scale_factor).ceil() > target {
        px(f32::from_bits(raw.to_bits().saturating_sub(1)))
    } else {
        length
    }
}

#[cfg(test)]
thread_local! {
    static BUILT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Where a document's blocks sit in their column, from the last frame that
/// laid all of them out.
#[derive(Default)]
pub(crate) struct BlockPlaces {
    /// Held, not just its address: a freed document's address can come back.
    document: Option<Arc<Vec<BlockNode>>>,
    size: Size<Pixels>,
    scale_factor: f32,
    places: Vec<Bounds<Pixels>>,
    /// Frames in a row that measured the same document at the same width.
    /// While a window resizes or a message streams this stays at zero, so
    /// the column keeps laying everything out.
    settled: u32,
    drifts: u32,
    /// Asked for at another width: a list measures rows it never prepaints,
    /// so the width change can only be noticed during layout.
    stale: bool,
}

impl BlockPlaces {
    pub(crate) fn forget(&mut self) {
        self.places.clear();
        self.settled = 0;
    }

    fn is_document(&self, document: &Arc<Vec<BlockNode>>) -> bool {
        self.document.as_ref().is_some_and(|known| Arc::ptr_eq(known, document))
    }

    fn known(&self, document: &Arc<Vec<BlockNode>>, scale_factor: f32) -> bool {
        self.is_document(document)
            && self.settled > 0
            && self.drifts < MAX_DRIFTS
            && !self.stale
            && !self.places.is_empty()
            && (self.scale_factor - scale_factor).abs() < f32::EPSILON
    }

    fn measured(
        &mut self,
        document: &Arc<Vec<BlockNode>>,
        size: Size<Pixels>,
        scale_factor: f32,
        places: Vec<Bounds<Pixels>>,
    ) {
        let same = self.is_document(document)
            && self.size.width == size.width
            && (self.scale_factor - scale_factor).abs() < f32::EPSILON;
        self.settled = if same { self.settled + 1 } else { 0 };
        if !same {
            self.drifts = 0;
        }
        self.stale = false;
        self.document = Some(document.clone());
        self.size = size;
        self.scale_factor = scale_factor;
        self.places = places;
    }

    fn drifted(&mut self) {
        self.drifts += 1;
        self.forget();
    }
}

/// The blocks of a document that does not scroll by itself. A chat row holds
/// a whole message, so every block used to be built, laid out and painted each
/// frame, on screen or not. Once their places are known only the blocks inside
/// the content mask are; the rest of the column is just its height.
///
/// Skipping stays off whenever something needs every block: a selection
/// learns its text from painted blocks, and a reveal or a fade from its own
/// block. `skip_unseen` says so.
pub(super) struct BlockColumn {
    id: ElementId,
    blocks: Arc<Vec<BlockNode>>,
    node_cx: NodeContext,
    places: Rc<RefCell<BlockPlaces>>,
    skip_unseen: bool,
    children: Vec<AnyElement>,
}

pub(crate) enum BlockColumnLayout {
    All(Vec<LayoutId>),
    Seen,
}

impl BlockColumn {
    pub(super) fn new(
        id: impl Into<ElementId>,
        blocks: Arc<Vec<BlockNode>>,
        node_cx: NodeContext,
        places: Rc<RefCell<BlockPlaces>>,
        skip_unseen: bool,
    ) -> Self {
        Self {
            id: id.into(),
            blocks,
            node_cx,
            places,
            skip_unseen,
            children: Vec::new(),
        }
    }

    fn render(&self, ix: usize, window: &mut Window, cx: &mut App) -> AnyElement {
        #[cfg(test)]
        BUILT.with(|built| built.set(built.get() + 1));
        let (is_first, prev) = flow_position(self.blocks.as_slice(), ix);
        self.blocks[ix].render_block(
            NodeRenderOptions {
                ix,
                is_first,
                prev,
                is_last: ix + 1 == self.blocks.len(),
                ..Default::default()
            },
            &self.node_cx,
            window,
            cx,
        )
    }
}

impl IntoElement for BlockColumn {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for BlockColumn {
    type RequestLayoutState = BlockColumnLayout;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let scale_factor = window.scale_factor();
        let places = self.places.borrow();
        if self.skip_unseen && places.known(&self.blocks, scale_factor) {
            let whole = places.size;
            let shared = self.places.clone();
            let layout = window.request_measured_layout(
                Style::default(),
                move |known, available, window, _| {
                    let scale = window.scale_factor();
                    let width = known.width.unwrap_or(match available.width {
                        AvailableSpace::Definite(width) => width,
                        _ => whole.width,
                    });
                    if same_snapped_width(width, whole.width, scale) {
                        return size(
                            exact_for_ceil(whole.width, scale),
                            known.height.unwrap_or_else(|| exact_for_ceil(whole.height, scale)),
                        );
                    }
                    // Text rewraps about in proportion until the next frame measures it.
                    shared.borrow_mut().stale = true;
                    let safe_width = if width > px(0.) { width } else { whole.width };
                    size(width, known.height.unwrap_or(whole.height * (whole.width / safe_width)))
                },
            );
            return (layout, BlockColumnLayout::Seen);
        }
        drop(places);

        self.children = (0..self.blocks.len())
            .map(|ix| self.render(ix, window, cx))
            .collect();
        let ids: Vec<_> = self
            .children
            .iter_mut()
            .map(|child| child.request_layout(window, cx))
            .collect();
        let layout = window.request_layout(Style::default(), ids.iter().copied(), cx);
        (layout, BlockColumnLayout::All(ids))
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) {
        match layout {
            BlockColumnLayout::All(ids) => {
                let places = ids
                    .iter()
                    .map(|id| {
                        let place = window.layout_bounds(*id);
                        Bounds::new(place.origin - bounds.origin, place.size)
                    })
                    .collect();
                self.places.borrow_mut().measured(&self.blocks, bounds.size, window.scale_factor(), places);
                for child in &mut self.children {
                    child.prepaint(window, cx);
                }
            }
            BlockColumnLayout::Seen => {
                let mask = window.content_mask().bounds;
                let places = self.places.borrow().places.clone();
                let resized = self.places.borrow().size.width != bounds.size.width;
                let mut drifted = false;
                for (ix, place) in places.iter().enumerate() {
                    let top = bounds.origin.y + place.origin.y;
                    if top >= mask.bottom() || top + place.size.height <= mask.top() {
                        continue;
                    }
                    let mut block = self.render(ix, window, cx);
                    let space = size(
                        AvailableSpace::Definite(place.size.width),
                        AvailableSpace::MinContent,
                    );
                    let laid = block.layout_as_root(space, window, cx);
                    drifted |= (laid.height - place.size.height).abs() > DRIFT;
                    block.prepaint_at(bounds.origin + place.origin, window, cx);
                    self.children.push(block);
                }
                // An image that loaded or a width that changed: the next
                // frames lay everything out again.
                if resized {
                    self.places.borrow_mut().forget();
                } else if drifted {
                    self.places.borrow_mut().drifted();
                }
                if resized || drifted {
                    window.request_animation_frame();
                }
            }
        }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        _: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        for child in &mut self.children {
            child.paint(window, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{BUILT, BlockPlaces, MAX_DRIFTS, exact_for_ceil, same_snapped_width};
    use crate::text::{TextView, TextViewState};
    use gpui::{
        AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
        ParentElement as _, Pixels, Render, ScrollHandle, StatefulInteractiveElement as _,
        Styled as _, TestAppContext, VisualTestContext, Window, div, point, px,
    };

    const BLOCKS: usize = 60;

    struct Row {
        state: Entity<TextViewState>,
        scroll: ScrollHandle,
        width: Pixels,
    }

    impl Render for Row {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().w(self.width).h(px(200.)).child(
                div().id("viewport").size_full().overflow_y_scroll().track_scroll(&self.scroll)
                    .child(TextView::new(&self.state).scrollable(false)),
            )
        }
    }

    fn document() -> String {
        (0..BLOCKS)
            .map(|ix| format!("Block {ix} says enough words to wrap on a narrow column of text."))
            .collect::<Vec<_>>()
            .join("\n\n")
    }

    fn open(cx: &mut TestAppContext) -> (Entity<Row>, &mut VisualTestContext) {
        cx.update(crate::init);
        let (row, cx) = cx.add_window_view(|_, cx| Row {
            state: cx.new(|cx| TextViewState::markdown(&document(), cx)),
            scroll: ScrollHandle::new(),
            width: px(300.),
        });
        cx.run_until_parked();
        (row, cx)
    }

    /// Blocks built by one frame.
    fn frame(cx: &mut VisualTestContext) -> usize {
        BUILT.with(|built| built.set(0));
        cx.update(|window, cx| window.draw(cx).clear(cx));
        BUILT.with(|built| built.get())
    }

    fn settle(cx: &mut VisualTestContext) {
        for _ in 0..4 {
            frame(cx);
        }
    }

    fn bottom(row: &Entity<Row>, cx: &VisualTestContext) -> Pixels {
        row.read_with(cx, |row, _| row.scroll.max_offset().y)
    }

    #[gpui::test]
    fn only_the_blocks_on_screen_are_built_once_their_places_are_known(cx: &mut TestAppContext) {
        let (row, cx) = open(cx);
        assert_eq!(frame(cx), BLOCKS, "the first frame measures every block");
        let whole = bottom(&row, cx);
        settle(cx);

        let seen = frame(cx);
        assert!(seen > 0 && seen < BLOCKS / 2, "built {seen} of {BLOCKS}");
        assert_eq!(bottom(&row, cx), whole, "skipping keeps the column's height");
    }

    #[gpui::test]
    fn scrolling_builds_the_blocks_that_come_into_view(cx: &mut TestAppContext) {
        let (row, cx) = open(cx);
        settle(cx);
        let whole = bottom(&row, cx);
        row.update(cx, |row, _| row.scroll.set_offset(point(px(0.), -whole)));

        let seen = frame(cx);
        assert!(seen > 0 && seen < BLOCKS / 2, "built {seen} of {BLOCKS}");
        assert_eq!(bottom(&row, cx), whole);
    }

    /// A selection learns its text from painted blocks.
    #[gpui::test]
    fn a_selection_builds_every_block(cx: &mut TestAppContext) {
        let (row, cx) = open(cx);
        settle(cx);
        row.update(cx, |row, cx| row.state.update(cx, |state, _| state.is_selecting = true));
        row.update(cx, |_, cx| cx.notify());
        assert_eq!(frame(cx), BLOCKS);
    }

    #[gpui::test]
    fn another_width_measures_again_and_settles(cx: &mut TestAppContext) {
        let (row, cx) = open(cx);
        settle(cx);
        let wide = bottom(&row, cx);
        row.update(cx, |row, cx| {
            row.width = px(150.);
            cx.notify();
        });
        settle(cx);
        settle(cx);

        assert!(bottom(&row, cx) > wide, "a narrower column wraps into more lines");
        let seen = frame(cx);
        assert!(seen < BLOCKS / 2, "built {seen} of {BLOCKS} after settling");
    }

    #[test]
    fn a_block_that_keeps_missing_its_place_stops_the_skipping() {
        let document = std::sync::Arc::new(Vec::new());
        let whole = gpui::size(px(300.), px(900.));
        let place = vec![gpui::Bounds::new(point(px(0.), px(0.)), whole)];
        let mut places = BlockPlaces::default();
        places.measured(&document, whole, 1.0, place.clone());
        places.measured(&document, whole, 1.0, place.clone());
        assert!(places.known(&document, 1.0));
        for _ in 0..MAX_DRIFTS {
            places.drifted();
            places.measured(&document, whole, 1.0, place.clone());
            places.measured(&document, whole, 1.0, place.clone());
        }
        assert!(!places.known(&document, 1.0));
        let wider = gpui::size(px(400.), px(900.));
        places.measured(&document, wider, 1.0, place.clone());
        places.measured(&document, wider, 1.0, place);
        assert!(places.known(&document, 1.0), "another width starts over");
    }

    #[test]
    fn a_stale_column_is_measured_again() {
        let document = std::sync::Arc::new(Vec::new());
        let whole = gpui::size(px(300.), px(900.));
        let place = vec![gpui::Bounds::new(point(px(0.), px(0.)), whole)];
        let mut places = BlockPlaces::default();
        places.measured(&document, whole, 1.0, place.clone());
        places.measured(&document, whole, 1.0, place.clone());
        places.stale = true;
        assert!(!places.known(&document, 1.0));
        places.measured(&document, whole, 1.0, place);
        assert!(places.known(&document, 1.0));
    }

    #[test]
    fn same_snapped_width_and_exact_for_ceil_cover_fractional_scales() {
        for scale in [0.75_f32, 1.0, 1.1, 1.2, 1.25, 1.5, 1.75, 2.0, 3.0] {
            for n in 1..4000 {
                let whole = px(n as f32 / scale);
                let adjusted = exact_for_ceil(whole, scale);
                assert_eq!((f32::from(adjusted) * scale).ceil(), n as f32, "scale={scale} n={n}");
                assert!(same_snapped_width(px((n as f32 + 0.95) / scale), whole, scale), "scale={scale} n={n}");
                assert!(same_snapped_width(px((n as f32 - 0.95) / scale), whole, scale), "scale={scale} n={n}");
                assert!(!same_snapped_width(px((n + 1) as f32 / scale), whole, scale), "scale={scale} n={n}");
                if n > 1 {
                    assert!(!same_snapped_width(px((n - 1) as f32 / scale), whole, scale), "scale={scale} n={n}");
                }
            }
        }
    }

    #[gpui::test]
    fn fractional_width_does_not_oscillate_or_change_height(cx: &mut TestAppContext) {
        struct FlexRow {
            state: Entity<TextViewState>,
            scroll: ScrollHandle,
        }
        impl Render for FlexRow {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                // Percentage + centering mirrors `row_frame` + `column_box`: Taffy resolves
                // `395 * 0.76 = 300.2` (unsnapped) while `bounds.size.width` snaps to `301.0`.
                div().w(px(395.)).h(px(200.)).flex().justify_center().child(
                    div().w(gpui::relative(0.76)).h_full().child(
                        div().id("viewport").size_full().overflow_y_scroll().track_scroll(&self.scroll)
                            .child(TextView::new(&self.state).scrollable(false)),
                    ),
                )
            }
        }
        cx.update(crate::init);
        let (row, cx) = cx.add_window_view(|_, cx| FlexRow {
            state: cx.new(|cx| TextViewState::markdown(&document(), cx)),
            scroll: ScrollHandle::new(),
        });
        cx.run_until_parked();
        settle(cx);
        let whole = row.read_with(cx, |row, _| row.scroll.max_offset().y);
        for _ in 0..6 {
            let built = frame(cx);
            assert!(built > 0 && built < BLOCKS / 2, "must stay in Seen without ping-ponging to All, built {built} of {BLOCKS}");
            assert_eq!(row.read_with(cx, |row, _| row.scroll.max_offset().y), whole, "height must stay identical across redraws");
        }
    }

    #[gpui::test]
    fn new_text_measures_again(cx: &mut TestAppContext) {
        let (row, cx) = open(cx);
        settle(cx);
        let before = bottom(&row, cx);
        row.update(cx, |row, cx| {
            row.state.update(cx, |state, cx| state.set_text(&format!("{}\n\nOne more block.", document()), cx));
        });
        cx.run_until_parked();
        settle(cx);
        assert!(bottom(&row, cx) > before);
    }
}
