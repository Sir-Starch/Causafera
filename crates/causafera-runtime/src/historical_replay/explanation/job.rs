//! An explanation as work that owns what it reads.
//!
//! Taking a job copies what the question needs from the head state and opens the
//! journal for reading at that head. Running it replays history and never
//! touches the session, which may commit ticks meanwhile.

use std::sync::Arc;

use causafera_core::EventAddressV1;
use causafera_types::{ChartChunkCoord, SimulationTime};

use super::material::LoopHead;
use super::water::WaterHead;
use super::{AddressedExplanation, Reading};
use crate::{DurableSession, MaterialSurfaceId, RuntimeError};

/// What to explain, over the history up to the head. A question that names no
/// event is about the head.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExplanationQuery {
    /// The water over `scope` after the head tick, or for the batch whose
    /// conservation check is `batch`.
    Water {
        scope: Option<ChartChunkCoord>,
        batch: Option<EventAddressV1>,
    },
    /// That the head tick, or the tick of `batch`, conserved heat.
    Thermal { batch: Option<EventAddressV1> },
    /// The latest heat `surface` exchanged, or the one `exchange` recorded.
    SurfaceHeat {
        surface: MaterialSurfaceId,
        exchange: Option<EventAddressV1>,
    },
    /// The loop through `surface`, or through the surface gated last.
    SurfaceLoop { surface: Option<MaterialSurfaceId> },
}

/// A question with what it took from the head state.
enum Question {
    Water(WaterHead, Option<EventAddressV1>),
    Thermal(Option<EventAddressV1>),
    SurfaceHeat {
        surface: MaterialSurfaceId,
        retained: i64,
        exchange: Option<EventAddressV1>,
    },
    SurfaceLoop(LoopHead),
}

/// One explanation waiting to be answered, on any thread. It answers for the
/// head it was taken at, whatever is committed later.
pub struct ExplanationJob {
    reading: Reading,
    question: Question,
}

impl ExplanationJob {
    /// The head tick the job was taken at.
    pub fn time(&self) -> SimulationTime {
        self.reading.time
    }

    /// The answer. `None` if `cancel`, asked before each replayed tick,
    /// answered `true` first.
    pub fn run(
        &self,
        cancel: &mut dyn FnMut() -> bool,
    ) -> Result<Option<AddressedExplanation>, RuntimeError> {
        let reading = &self.reading;
        match &self.question {
            Question::Water(head, batch) => reading.hydrology(head, *batch, cancel),
            Question::Thermal(batch) => reading.thermal(*batch, cancel),
            &Question::SurfaceHeat {
                surface,
                retained,
                exchange,
            } => reading.surface_heat(surface, retained, exchange, cancel),
            Question::SurfaceLoop(head) => reading.surface_loop(head, cancel),
        }
    }
}

impl DurableSession {
    /// `query` as a job that owns what it reads, so that this session can go on
    /// committing ticks while it is answered. Taking it copies from the head
    /// state and replays nothing.
    pub fn explanation_job(&self, query: ExplanationQuery) -> Result<ExplanationJob, RuntimeError> {
        let question = match query {
            ExplanationQuery::Water { scope, batch } => Question::Water(
                self.water_head(scope, batch.map(|batch| batch.completed_tick))?,
                batch,
            ),
            ExplanationQuery::Thermal { batch } => Question::Thermal(batch),
            ExplanationQuery::SurfaceHeat { surface, exchange } => Question::SurfaceHeat {
                surface,
                retained: self.retained_heat(surface)?,
                exchange,
            },
            ExplanationQuery::SurfaceLoop { surface } => {
                Question::SurfaceLoop(self.loop_head(surface)?)
            }
        };
        let journal = self.read_history(|journal, _| Ok(journal.reader()?))?;
        let world_seed = self.runtime().lock_state()?.config.deterministic.world_seed;
        Ok(ExplanationJob {
            reading: Reading {
                journal,
                pages: self.pages().clone(),
                cache: Arc::clone(&self.replayed),
                time: self.current_time(),
                world_seed,
            },
            question,
        })
    }

    /// Takes the job for `query` and runs it here.
    fn explain(
        &self,
        query: ExplanationQuery,
        cancel: &mut dyn FnMut() -> bool,
    ) -> Result<Option<AddressedExplanation>, RuntimeError> {
        self.explanation_job(query)?.run(cancel)
    }

    /// The storage, forcing, conservation and transfer claims V9 makes over
    /// `scope` after the head tick. `None` if `cancel` answered `true` first.
    pub fn hydrology_explanation(
        &self,
        scope: Option<ChartChunkCoord>,
        cancel: &mut dyn FnMut() -> bool,
    ) -> Result<Option<AddressedExplanation>, RuntimeError> {
        self.explain(ExplanationQuery::Water { scope, batch: None }, cancel)
    }

    /// The claims V9 makes over `scope` for the batch whose conservation check
    /// is `batch`: unknown if the history holds no such event. A batch of more
    /// transfers than one evidence page is refused, as V9 refuses it.
    pub fn hydrology_explanation_for_batch(
        &self,
        batch: EventAddressV1,
        scope: Option<ChartChunkCoord>,
        cancel: &mut dyn FnMut() -> bool,
    ) -> Result<Option<AddressedExplanation>, RuntimeError> {
        let batch = Some(batch);
        self.explain(ExplanationQuery::Water { scope, batch }, cancel)
    }

    /// The claim that the head tick conserved heat. `None` if `cancel`
    /// answered `true` first.
    pub fn thermal_conservation_explanation(
        &self,
        cancel: &mut dyn FnMut() -> bool,
    ) -> Result<Option<AddressedExplanation>, RuntimeError> {
        self.explain(ExplanationQuery::Thermal { batch: None }, cancel)
    }

    /// The same claim for the tick whose conservation check is `batch`,
    /// unknown if the history holds no such event.
    pub fn thermal_conservation_explanation_for_batch(
        &self,
        batch: EventAddressV1,
        cancel: &mut dyn FnMut() -> bool,
    ) -> Result<Option<AddressedExplanation>, RuntimeError> {
        let batch = Some(batch);
        self.explain(ExplanationQuery::Thermal { batch }, cancel)
    }

    /// The latest exchange of `surface` that V9's bounded window would still
    /// hold, or unknown. `None` if `cancel` answered `true` first.
    pub fn material_surface_thermal_explanation(
        &self,
        surface: MaterialSurfaceId,
        cancel: &mut dyn FnMut() -> bool,
    ) -> Result<Option<AddressedExplanation>, RuntimeError> {
        let exchange = None;
        self.explain(ExplanationQuery::SurfaceHeat { surface, exchange }, cancel)
    }

    /// The exchange of `surface` recorded by the event `exchange`, or unknown.
    pub fn material_surface_thermal_explanation_for_event(
        &self,
        surface: MaterialSurfaceId,
        exchange: EventAddressV1,
        cancel: &mut dyn FnMut() -> bool,
    ) -> Result<Option<AddressedExplanation>, RuntimeError> {
        let exchange = Some(exchange);
        self.explain(ExplanationQuery::SurfaceHeat { surface, exchange }, cancel)
    }

    /// The loop through `surface`, or through the surface gated last. `None` if
    /// `cancel` answered `true` first.
    pub fn material_surface_loop_explanation(
        &self,
        surface: Option<MaterialSurfaceId>,
        cancel: &mut dyn FnMut() -> bool,
    ) -> Result<Option<AddressedExplanation>, RuntimeError> {
        self.explain(ExplanationQuery::SurfaceLoop { surface }, cancel)
    }
}
