//! Cross-screen shared-element (`HeroTag`) FLIP transitions between [`RouteSlot`](super::RouteSlot)s.
//!
//! Captures logical bounding boxes on matching [`HeroTag`] elements in the outgoing screen and
//! injects inverted [`SpringTransform`] translation + scale deltas onto matching incoming elements.

use alloc::vec::Vec;

use bevy::{
    prelude::*,
    ui::{ComputedNode, UiGlobalTransform},
};
use vut_core::{FlipDelta, InlineStr, MotionPolicy, SpringSpec};

use crate::{
    animations::{MotionSettings, SpringTransform},
    bounds::CachedLogicalBounds,
};

/// Inline UTF-8 byte capacity for [`HeroTag`] identifiers (zero heap allocation).
pub const HERO_TAG_MAX_BYTES: usize = 64;

const INLINE_HERO_CAPACITY: usize = 4;
const MAX_HERO_LAYOUT_WAIT_TICKS: u8 = 4;
const MIN_HERO_SCALE: f32 = 0.25;
const MAX_HERO_SCALE: f32 = 4.0;
const MIN_SIGNIFICANT_SCALE_DELTA: f32 = 0.02;

/// Stack-inline table storing up to 4 shared-element [`HeroTag`] source rects with zero heap
/// allocation, spilling seamlessly to `Vec` only when `>= 5` heroes transition simultaneously.
#[derive(Debug, Clone)]
pub(crate) struct HeroSourceMap {
    inline: [(InlineStr<HERO_TAG_MAX_BYTES>, [f32; 4], Entity); INLINE_HERO_CAPACITY],
    inline_len: u8,
    overflow: Vec<(InlineStr<HERO_TAG_MAX_BYTES>, [f32; 4], Entity)>,
}

impl Default for HeroSourceMap {
    fn default() -> Self {
        Self::new()
    }
}

impl HeroSourceMap {
    pub(crate) const fn new() -> Self {
        Self {
            inline: [(InlineStr::new(), [0.0; 4], Entity::PLACEHOLDER); INLINE_HERO_CAPACITY],
            inline_len: 0,
            overflow: Vec::new(),
        }
    }

    pub(crate) const fn is_empty(&self) -> bool {
        self.inline_len == 0
    }

    pub(crate) fn insert(
        &mut self,
        key: InlineStr<HERO_TAG_MAX_BYTES>,
        rect: [f32; 4],
        source_entity: Entity,
    ) {
        let len = usize::from(self.inline_len);
        for slot in &mut self.inline[..len] {
            if slot.0 == key {
                slot.1 = rect;
                slot.2 = source_entity;
                return;
            }
        }
        if len < INLINE_HERO_CAPACITY {
            self.inline[len] = (key, rect, source_entity);
            self.inline_len += 1;
            return;
        }
        for slot in &mut self.overflow {
            if slot.0 == key {
                slot.1 = rect;
                slot.2 = source_entity;
                return;
            }
        }
        self.overflow.push((key, rect, source_entity));
    }

    pub(crate) fn get(&self, key: &InlineStr<HERO_TAG_MAX_BYTES>) -> Option<([f32; 4], Entity)> {
        let len = usize::from(self.inline_len);
        for &(k, rect, ent) in &self.inline[..len] {
            if k == *key {
                return Some((rect, ent));
            }
        }
        for &(k, rect, ent) in &self.overflow {
            if k == *key {
                return Some((rect, ent));
            }
        }
        None
    }
}

/// Zero-allocation shared-element identifier matching a widget on an outgoing screen to its
/// counterpart on an incoming screen.
///
/// Automatically requires [`CachedLogicalBounds`] so `HiDPI`-normalized logical geometry is
/// maintained dirty-only by [`VutBoundsPlugin`](crate::bounds::VutBoundsPlugin).
/// Attach via [`WidgetNavigatorExt::hero_tag`](super::WidgetNavigatorExt::hero_tag) (`widget.hero_tag("album_42")`).
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[require(CachedLogicalBounds)]
pub struct HeroTag(pub InlineStr<HERO_TAG_MAX_BYTES>);

impl HeroTag {
    /// Creates a stack-inline shared-element [`HeroTag`] from `tag` (zero heap allocation).
    #[must_use]
    pub fn new(tag: impl AsRef<str>) -> Self {
        Self(InlineStr::from_str_truncated(tag.as_ref()))
    }

    /// Returns the UTF-8 tag slice.
    #[must_use]
    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }
}

#[derive(Component, Debug, Clone)]
pub(crate) struct PendingHeroFlights {
    pub(crate) sources: HeroSourceMap,
    pub(crate) spec: SpringSpec,
    pub(crate) ticks_waited: u8,
}

pub(crate) fn capture_outgoing_hero_bounds(world: &World, slot: Entity) -> HeroSourceMap {
    let mut out = HeroSourceMap::new();
    visit_outgoing_heroes(world, slot, &mut out);
    out
}

fn visit_outgoing_heroes(world: &World, entity: Entity, out: &mut HeroSourceMap) {
    if let Some(tag) = world.get::<HeroTag>(entity)
        && let Some(rect) = read_entity_logical_rect(world, entity)
    {
        out.insert(tag.0, rect, entity);
    }
    if let Some(children) = world.get::<Children>(entity) {
        for child in children.iter() {
            visit_outgoing_heroes(world, child, out);
        }
    }
}

fn read_entity_logical_rect(world: &World, entity: Entity) -> Option<[f32; 4]> {
    if let Some(b) = world.get::<CachedLogicalBounds>(entity)
        && b.valid
        && b.size.x > 0.5
        && b.size.y > 0.5
    {
        return Some([b.center.x, b.center.y, b.size.x, b.size.y]);
    }
    if let (Some(computed), Some(ui_gt)) = (
        world.get::<ComputedNode>(entity),
        world.get::<UiGlobalTransform>(entity),
    ) {
        let raw_inv = computed.inverse_scale_factor();
        let inv = if raw_inv.is_finite() && raw_inv > f32::EPSILON {
            raw_inv
        } else {
            1.0
        };
        let sz = computed.size() * inv;
        if sz.x > 0.5 && sz.y > 0.5 {
            let center = ui_gt.translation * inv;
            return Some([center.x, center.y, sz.x, sz.y]);
        }
    }
    None
}

#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct HeroTargetGeometry<'w, 's> {
    tags: Query<'w, 's, &'static HeroTag>,
    bounds: Query<'w, 's, &'static CachedLogicalBounds>,
    computed: Query<'w, 's, (&'static ComputedNode, &'static UiGlobalTransform)>,
    slot_transforms: Query<'w, 's, &'static UiTransform>,
}

struct HeroVisitStatus {
    matched_any: bool,
    waiting_for_layout: bool,
}

pub(crate) fn apply_pending_hero_flights(
    settings: Option<Res<'_, MotionSettings>>,
    mut pending_q: Query<'_, '_, (Entity, &mut PendingHeroFlights)>,
    children_q: Query<'_, '_, &Children>,
    geom: HeroTargetGeometry<'_, '_>,
    mut commands: Commands<'_, '_>,
) {
    let policy = settings.as_deref().map_or(MotionPolicy::Full, |s| s.policy);

    for (slot_entity, mut flight) in &mut pending_q {
        if !matches!(policy, MotionPolicy::Full) {
            commands.entity(slot_entity).remove::<PendingHeroFlights>();
            continue;
        }

        let slot_px_offset = geom
            .slot_transforms
            .get(slot_entity)
            .map_or(Vec2::ZERO, extract_px_translation);

        let mut status = HeroVisitStatus {
            matched_any: false,
            waiting_for_layout: false,
        };
        apply_hero_in_subtree(
            slot_entity,
            slot_px_offset,
            &flight,
            &children_q,
            &geom,
            &mut status,
            &mut commands,
        );

        flight.ticks_waited = flight.ticks_waited.saturating_add(1);
        if (status.matched_any && !status.waiting_for_layout)
            || flight.ticks_waited >= MAX_HERO_LAYOUT_WAIT_TICKS
        {
            commands.entity(slot_entity).remove::<PendingHeroFlights>();
        }
    }
}

fn apply_hero_in_subtree(
    entity: Entity,
    slot_px_offset: Vec2,
    flight: &PendingHeroFlights,
    children_q: &Query<'_, '_, &Children>,
    geom: &HeroTargetGeometry<'_, '_>,
    status: &mut HeroVisitStatus,
    commands: &mut Commands<'_, '_>,
) {
    if let Ok(tag) = geom.tags.get(entity)
        && let Some((src_rect, src_entity)) = flight.sources.get(&tag.0)
    {
        if let Some(mut dst_rect) = query_logical_rect(entity, geom) {
            // Subtract any transient slot entrance offset so the hero lands accurately on rest bounds.
            dst_rect[0] -= slot_px_offset.x;
            dst_rect[1] -= slot_px_offset.y;

            let delta = FlipDelta::between(src_rect, dst_rect);
            let sx = (src_rect[2] / dst_rect[2].max(1.0)).clamp(MIN_HERO_SCALE, MAX_HERO_SCALE);
            let sy = (src_rect[3] / dst_rect[3].max(1.0)).clamp(MIN_HERO_SCALE, MAX_HERO_SCALE);

            if delta.is_significant()
                || (sx - 1.0).abs() >= MIN_SIGNIFICANT_SCALE_DELTA
                || (sy - 1.0).abs() >= MIN_SIGNIFICANT_SCALE_DELTA
            {
                let sp = SpringTransform::from_flip_2d(
                    Vec2::new(delta.dx, delta.dy),
                    Vec2::new(sx, sy),
                    flight.spec,
                );
                let init_tf = sp.current_ui_transform();
                let dx_dy = Vec2::new(delta.dx, delta.dy);
                let scale_2d = Vec2::new(sx, sy);
                commands
                    .entity(entity)
                    .queue(move |mut e: EntityWorldMut<'_>| {
                        let inv = e
                            .get::<ComputedNode>()
                            .map_or(1.0, |c| c.inverse_scale_factor().max(1.0e-4));
                        let phys_delta = dx_dy / inv;
                        if let Some(mut gt) = e.get_mut::<UiGlobalTransform>() {
                            let aff: bevy::math::Affine2 = (*gt.as_ref()).into();
                            *gt = UiGlobalTransform::from(bevy::math::Affine2 {
                                matrix2: aff.matrix2 * bevy::math::Mat2::from_diagonal(scale_2d),
                                translation: aff.translation + phys_delta,
                            });
                        }
                        e.insert((sp, init_tf));
                    });
                // Hide the matched outgoing duplicate so only one shared element is visible in flight.
                if src_entity != Entity::PLACEHOLDER && src_entity != entity {
                    commands
                        .entity(src_entity)
                        .queue(|mut e: EntityWorldMut<'_>| {
                            e.insert(crate::surfaces::SubtreeOpacity(0.0));
                        });
                }
            }
            status.matched_any = true;
        } else {
            status.waiting_for_layout = true;
        }
    }

    if let Ok(children) = children_q.get(entity) {
        for child in children.iter() {
            apply_hero_in_subtree(
                child,
                slot_px_offset,
                flight,
                children_q,
                geom,
                status,
                commands,
            );
        }
    }
}

const fn extract_px_translation(tf: &UiTransform) -> Vec2 {
    let x = match tf.translation.x {
        Val::Px(v) if v.is_finite() => v,
        _ => 0.0,
    };
    let y = match tf.translation.y {
        Val::Px(v) if v.is_finite() => v,
        _ => 0.0,
    };
    Vec2::new(x, y)
}

fn query_logical_rect(entity: Entity, geom: &HeroTargetGeometry<'_, '_>) -> Option<[f32; 4]> {
    // Prefer freshly computed `UiSystems::Layout` geometry on frame 0; fall back to
    // `CachedLogicalBounds` in headless ECS tests that seed logical rects directly.
    if let Ok((computed, ui_gt)) = geom.computed.get(entity) {
        let raw_inv = computed.inverse_scale_factor();
        let inv = if raw_inv.is_finite() && raw_inv > f32::EPSILON {
            raw_inv
        } else {
            1.0
        };
        let sz = computed.size() * inv;
        if sz.x > 0.5 && sz.y > 0.5 {
            let c = ui_gt.translation * inv;
            return Some([c.x, c.y, sz.x, sz.y]);
        }
    }
    if let Ok(b) = geom.bounds.get(entity)
        && b.valid
        && b.size.x > 0.5
        && b.size.y > 0.5
    {
        return Some([b.center.x, b.center.y, b.size.x, b.size.y]);
    }
    None
}
