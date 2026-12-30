//! The loop through a material surface: contact, mana, and the gate it moves.
//!
//! V9 reads a window of the last transitions. A session that founded its world
//! still holds that window and answers from it. No saved state keeps it, so a
//! resumed session replays one: the last [`crate::MAX_MATERIAL_SURFACE_TRANSITIONS`] ticks, and
//! further back in spans of that length until a mana effect on the surface is
//! found. A history followed back to its first tick takes the founding's own
//! transitions from the founding, rebuilt from the recipe; an upgraded history
//! does not have them. The transition described is then V9's. The window's start is V9's
//! only while the history is no longer than one span: past that, V9 may still
//! hold older mana-affected transitions than this window reaches.

use causafera_core::EventAddressV1;
use causafera_explanation::{
    ComparisonContext, ExplanationClaim, MATERIAL_SURFACE_LOOP_CLAIM_SCHEMA,
    MaterialSurfaceLocalManaTransitionClaim, MaterialSurfaceLoopClaim, NumericClaimValue,
};

use super::{AddressedExplanation, Cited, INVALID, Reading, invalid};
use crate::material_surface::push_into_window;
use crate::{
    AuditTap, DurableSession, EXPERIMENT_RECIPE_MANA_SOURCE_EVENT_KIND, EventLookup,
    MANA_EVENT_KIND, MaterialContactEvidence, MaterialGateEvidence, MaterialSurfaceId, Runtime,
    RuntimeConfig, RuntimeError,
};

/// The transitions replayed so far, oldest first.
#[derive(Clone, Default)]
struct Span {
    contacts: Vec<MaterialContactEvidence>,
    gates: Vec<MaterialGateEvidence>,
}

impl Span {
    /// The surface described: the asked one, else the one gated last.
    fn scope(&self, asked: Option<MaterialSurfaceId>) -> Option<MaterialSurfaceId> {
        asked.or_else(|| self.gates.last().map(|gate| gate.id))
    }

    fn shows_mana_effect(&self, asked: Option<MaterialSurfaceId>) -> bool {
        let scope = self.scope(asked);
        self.contacts
            .iter()
            .any(|contact| contact.mana_effect.is_some() && scope.is_none_or(|id| contact.id == id))
    }
}

/// What V9's bounded window keeps of `all`: a full one drops its oldest
/// expendable item, or its oldest, to take another.
fn window<T>(all: Vec<T>, expendable: impl Fn(&T) -> bool) -> Vec<T> {
    let mut held = Vec::new();
    for item in all {
        push_into_window(&mut held, item, &expendable);
    }
    held
}

/// The transition of `scope` V9 describes.
fn described(
    contacts: &[MaterialContactEvidence],
    scope: Option<MaterialSurfaceId>,
    asked: Option<MaterialSurfaceId>,
) -> Option<&MaterialContactEvidence> {
    let scoped = || {
        contacts
            .iter()
            .rev()
            .filter(move |contact| scope.is_none_or(|id| contact.id == id))
    };
    scoped()
        .find(|contact| contact.mana_effect.is_some())
        .or_else(|| scoped().find(|contact| contact.contact.is_some()))
        .or_else(|| scope.and_then(|_| scoped().next()))
        .or_else(|| asked.is_none().then(|| contacts.last()).flatten())
}

/// What a surface loop question takes from the head state.
pub(super) struct LoopHead {
    surface: Option<MaterialSurfaceId>,
    window: Window,
    /// Recipe mana sources that ran: address, intensity before and after.
    sources: Vec<(EventAddressV1, i64, i64)>,
    repeated_structure_observed: bool,
}

/// Where the window of surface transitions comes from.
enum Window {
    /// The session founded its world, so its state held the whole window.
    Held(Span),
    /// No saved state keeps it: the history is replayed, and the founding is
    /// rebuilt from this recipe.
    Replayed(Box<RuntimeConfig>),
}

impl DurableSession {
    pub(super) fn loop_head(
        &self,
        surface: Option<MaterialSurfaceId>,
    ) -> Result<LoopHead, RuntimeError> {
        let held = self.holds_whole_windows();
        let state = self.runtime().lock_state()?;
        let window = if held {
            let (contacts, gates) =
                state.material_window(|trace| state.traces.address(trace).ok_or(INVALID))?;
            Window::Held(Span { contacts, gates })
        } else {
            Window::Replayed(Box::new(state.config.clone()))
        };
        let sources = state
            .executed_experiment_recipe_mana_sources
            .iter()
            .filter_map(|source| {
                Some((
                    state.traces.address(source.source_trace)?,
                    source.before_intensity,
                    source.after_intensity,
                ))
            })
            .collect();
        Ok(LoopHead {
            surface,
            window,
            sources,
            repeated_structure_observed: state.pattern_history.samples().count() >= 2,
        })
    }
}

impl Reading {
    /// The loop through the head's surface, or through the surface gated last.
    /// `None` if `cancel` answered `true` first.
    pub(super) fn surface_loop(
        &self,
        head: &LoopHead,
        cancel: &mut dyn FnMut() -> bool,
    ) -> Result<Option<AddressedExplanation>, RuntimeError> {
        let time = self.time;
        let surface = head.surface;
        let held = match &head.window {
            Window::Held(span) => (!cancel()).then(|| span.clone()),
            Window::Replayed(config) => self.replayed_span(surface, config, cancel)?,
        };
        let Some(span) = held else {
            return Ok(None);
        };
        let contacts = window(span.contacts, |contact| contact.mana_effect.is_none());
        let gates = window(span.gates, |gate| !gate.after_active);
        let scope = surface.or_else(|| gates.last().map(|gate| gate.id));
        let transition = described(&contacts, scope, surface).ok_or(
            RuntimeError::InvalidSnapshot("missing material surface transition history"),
        )?;
        let observation_start = contacts.first().map_or(time, |first| first.occurred_at);

        let Some(contact_trace) = transition.contact else {
            let cited = Cited::new(Vec::new());
            let claim = ExplanationClaim::unknown(
                MATERIAL_SURFACE_LOOP_CLAIM_SCHEMA,
                NumericClaimValue::range(transition.before_condition, transition.after_condition)
                    .map_err(invalid)?,
                ComparisonContext::None,
            )
            .map_err(invalid)?;
            let local = MaterialSurfaceLocalManaTransitionClaim::unknown(transition.mana_total)
                .map_err(invalid)?;
            return cited
                .report(self.world_seed, time, vec![claim, local])
                .map(Some);
        };

        let Some(mana_transition) = self.mana_transition(transition.mana_effect, cancel)? else {
            return Ok(None);
        };
        let source = head
            .sources
            .iter()
            .find(|(address, ..)| Some(*address) == mana_transition);
        let gate = gates.iter().rev().find(|gate| gate.id == transition.id);

        let mut events = vec![contact_trace];
        events.extend(transition.mana_effect);
        events.extend(mana_transition);
        if let Some(gate) = gate {
            events.extend([gate.local_mana, gate.transition]);
            events.extend(gate.contact);
        }
        let cited = Cited::new(events);
        let position = |address: EventAddressV1| cited.position(address);
        let mut claims = MaterialSurfaceLoopClaim {
            before_condition: transition.before_condition,
            after_condition: transition.after_condition,
            mana_total: transition.mana_total,
            observation_start,
            observation_end: time,
            contact_trace: position(contact_trace),
            mana_effect_trace: transition.mana_effect.map(position),
            mana_transition_trace: mana_transition.map(position),
            mana_before: source.map(|&(_, before, _)| before),
            mana_after: source.map(|&(.., after)| after),
            repeated_structure_observed: head.repeated_structure_observed,
        }
        .to_explanation_claims()
        .map_err(invalid)?;
        claims.push(match gate {
            Some(gate) => MaterialSurfaceLocalManaTransitionClaim {
                local_mana_before: gate.local_mana_before,
                local_mana_after: gate.local_mana_after,
                local_mana_trace: position(gate.local_mana),
                gate_transition_trace: position(gate.transition),
                contact_trace: gate.contact.map(position),
            }
            .to_explanation_claim()
            .map_err(invalid)?,
            None => MaterialSurfaceLocalManaTransitionClaim::unknown(transition.mana_total)
                .map_err(invalid)?,
        });
        cited.report(self.world_seed, time, claims).map(Some)
    }

    /// Replays back from the head until the window shows a mana effect on the
    /// surface or the history ends.
    fn replayed_span(
        &self,
        surface: Option<MaterialSurfaceId>,
        config: &RuntimeConfig,
        cancel: &mut dyn FnMut() -> bool,
    ) -> Result<Option<Span>, RuntimeError> {
        let walked = self.walk_back(
            cancel,
            |span: &mut Span, evidence| {
                span.contacts.extend(evidence.material_contacts);
                span.gates.extend(evidence.material_gates);
            },
            |older, mut newer| {
                older.contacts.append(&mut newer.contacts);
                older.gates.append(&mut newer.gates);
            },
            |span| span.shows_mana_effect(surface),
        )?;
        let Some((span, founded)) = walked else {
            return Ok(None);
        };
        if !founded {
            return Ok(Some(span));
        }
        // The founding is a whole world too.
        let Some(_held) = self.cache.slot.wait(cancel) else {
            return Ok(None);
        };
        if cancel() {
            return Ok(None);
        }
        let mut founding = founding_span(config)?;
        founding.contacts.extend(span.contacts);
        founding.gates.extend(span.gates);
        Ok(Some(founding))
    }

    /// The mana change among the causes of `effect`, if there was one; `None`
    /// if `cancel` answered `true` first.
    fn mana_transition(
        &self,
        effect: Option<EventAddressV1>,
        cancel: &mut dyn FnMut() -> bool,
    ) -> Result<Option<Option<EventAddressV1>>, RuntimeError> {
        let Some(effect) = effect else {
            return Ok(Some(None));
        };
        let causes = match self.event(effect, cancel)? {
            EventLookup::Found { witness, .. } => witness.causes,
            EventLookup::Cancelled => return Ok(None),
            _ => return Ok(Some(None)),
        };
        for cause in causes {
            match self.event(cause, cancel)? {
                EventLookup::Found { witness, .. } => {
                    let kind = witness.kind.raw();
                    if kind == MANA_EVENT_KIND || kind == EXPERIMENT_RECIPE_MANA_SOURCE_EVENT_KIND {
                        return Ok(Some(Some(cause)));
                    }
                }
                EventLookup::Cancelled => return Ok(None),
                _ => {}
            }
        }
        Ok(Some(None))
    }
}

/// The transitions of the founding, which no tick replays.
fn founding_span(config: &RuntimeConfig) -> Result<Span, RuntimeError> {
    let founded = Runtime::new_continuation(config.clone(), AuditTap::None)?;
    let state = founded.lock_state()?;
    let (contacts, gates) =
        state.material_window(|trace| state.traces.address(trace).ok_or(INVALID))?;
    Ok(Span { contacts, gates })
}
