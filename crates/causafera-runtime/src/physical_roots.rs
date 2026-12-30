//! The physical identity of a state (plan section D): where matter, water,
//! heat, mana and bodies are, and nothing of how they came to be there.
//!
//! It names no event and no count of events, so two histories that reach the
//! same values have the same physical root, and a V9 and a V10 session of one
//! world agree. It also leaves out the recipe, work still pending, what agents
//! believe, the resolution a region is computed at and the numbering of
//! objects. It is not the identity of a future: that is the continuation root.

use causafera_persistence::LittleEndianEncoder;

use crate::snapshot_sections::{
    encode_body, encode_chart_chunk, encode_hydraulic_fraction, encode_hydrology_boundaries,
    encode_hydrology_cell, encode_hydrology_substrate,
};
use crate::{Runtime, RuntimeError, RuntimeState};

/// What the root of one domain covers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PhysicalDomain {
    /// Elevation, surface material and roughness.
    Terrain,
    /// Water in cells and conveyances, the ground it moves through and the
    /// boundaries of the grid.
    Water,
    /// Thermal energy and the reservoirs that supply it.
    Heat,
    /// Mana intensity.
    Mana,
    /// The observed patterns the mana field reads.
    Patterns,
    /// Condition, wear, gate and retained heat of material surfaces.
    Material,
    /// The bodies and sensors of actors, and objects.
    Bodies,
    /// People held in aggregate, and the matter they took and gave.
    Population,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PhysicalRoots {
    /// Each domain's root, in the order [`PhysicalDomain`] declares them.
    pub domains: Vec<(PhysicalDomain, [u8; 32])>,
    /// The root of the whole.
    pub root: [u8; 32],
}

const DOMAIN_LABEL: &[u8] = b"cf/physical/v1/domain";
const ROOT_LABEL: &[u8] = b"cf/physical/v1/root";

/// Hashes what is written to it a piece at a time.
struct Hashing {
    hasher: blake3::Hasher,
    pending: Vec<u8>,
}

impl Hashing {
    fn new(domain: PhysicalDomain) -> Self {
        let mut hasher = blake3::Hasher::new();
        hasher.update(DOMAIN_LABEL);
        hasher.update(&[domain as u8]);
        Self {
            hasher,
            pending: Vec::new(),
        }
    }

    fn write(&mut self, piece: impl FnOnce(&mut LittleEndianEncoder<'_>)) {
        piece(&mut LittleEndianEncoder::new(&mut self.pending));
        if self.pending.len() >= 1 << 16 {
            self.hasher.update(&self.pending);
            self.pending.clear();
        }
    }

    fn count(&mut self, count: usize) {
        self.write(|enc| enc.write_u64(count as u64));
    }

    fn finish(mut self) -> [u8; 32] {
        self.hasher.update(&self.pending);
        causafera_core::cost_profile::hashed(self.hasher.count());
        *self.hasher.finalize().as_bytes()
    }
}

impl Runtime {
    /// The physical identity of the state at the last completed tick.
    pub fn physical_roots(&self) -> Result<PhysicalRoots, RuntimeError> {
        let state = self.lock_state()?;
        if let Some(error) = state.failure.clone() {
            return Err(error);
        }
        Ok(state.physical_roots())
    }
}

impl RuntimeState {
    fn physical_roots(&self) -> PhysicalRoots {
        use PhysicalDomain as Domain;
        let domains = vec![
            (Domain::Terrain, self.terrain_root()),
            (Domain::Water, self.water_root()),
            (Domain::Heat, self.heat_root()),
            (Domain::Mana, self.mana_root()),
            (Domain::Patterns, self.pattern_root()),
            (Domain::Material, self.material_root()),
            (Domain::Bodies, self.body_root()),
            (Domain::Population, self.population_root()),
        ];
        let mut hasher = blake3::Hasher::new();
        hasher.update(ROOT_LABEL);
        for (domain, root) in &domains {
            hasher.update(&[*domain as u8]);
            hasher.update(root);
        }
        causafera_core::cost_profile::hashed(hasher.count());
        PhysicalRoots {
            root: *hasher.finalize().as_bytes(),
            domains,
        }
    }

    fn terrain_root(&self) -> [u8; 32] {
        let mut out = Hashing::new(PhysicalDomain::Terrain);
        out.count(self.carrier_adapters.len());
        for (chunk, carrier) in &self.carrier_adapters {
            let terrain = &carrier.terrain;
            out.write(|enc| {
                encode_chart_chunk(enc, *chunk);
                enc.write_u64(terrain.elevations().len() as u64);
                for elevation in terrain.elevations() {
                    enc.write_i64(i64::from(elevation.millimetres()));
                }
                enc.write_u64(terrain.surface_materials().len() as u64);
                for material in terrain.surface_materials() {
                    enc.write_u64(material.raw());
                }
                enc.write_u64(terrain.roughness().len() as u64);
                for roughness in terrain.roughness() {
                    enc.write_u64(u64::from(roughness.millimetres()));
                }
            });
        }
        out.finish()
    }

    fn water_root(&self) -> [u8; 32] {
        let mut out = Hashing::new(PhysicalDomain::Water);
        let water = &self.hydrology;
        out.write(|enc| enc.write_u8(u8::from(water.enabled)));
        if !water.enabled {
            return out.finish();
        }
        out.write(|enc| encode_hydrology_boundaries(enc, &water.boundaries));
        out.count(water.fields.fields().len());
        for (chunk, field) in water.fields.fields() {
            out.write(|enc| encode_chart_chunk(enc, *chunk));
            for cell in field.cells() {
                let storage = cell.storage();
                out.write(|enc| {
                    enc.write_u64(storage.surface.get());
                    enc.write_u64(storage.soil.get());
                    enc.write_u64(storage.groundwater.get());
                });
            }
            for ground in field.substrate() {
                out.write(|enc| encode_hydrology_substrate(enc, ground));
            }
        }
        out.count(water.conveyance.edges().len());
        for edge in water.conveyance.edges() {
            out.write(|enc| {
                encode_hydrology_cell(enc, edge.key().low());
                encode_hydrology_cell(enc, edge.key().high());
                encode_hydrology_cell(enc, edge.outlet());
                enc.write_u64(edge.storage().get());
                enc.write_u64(edge.capacity().get());
                encode_hydraulic_fraction(enc, edge.release());
                enc.write_u64(edge.inlet_capacity_per_tick().get());
            });
        }
        out.finish()
    }

    fn heat_root(&self) -> [u8; 32] {
        let mut out = Hashing::new(PhysicalDomain::Heat);
        out.count(self.thermal_fields.fields().len());
        for field in self.thermal_fields.fields().values() {
            out.write(|enc| {
                encode_chart_chunk(enc, field.chunk());
                enc.write_u8(field.extent());
                for energy in field.energy() {
                    enc.write_i64(energy.get());
                }
            });
        }
        out.count(self.thermal_reservoirs.len());
        for reservoir in self.thermal_reservoirs.values() {
            out.write(|enc| {
                enc.write_u64(reservoir.id.raw());
                encode_chart_chunk(enc, reservoir.target.chunk);
                enc.write_u64(u64::from(reservoir.target.cell_index));
                enc.write_i64(reservoir.budget.get());
                match reservoir.schedule {
                    causafera_domains::ThermalReservoirSchedule::PerTick(amount) => {
                        enc.write_u8(1);
                        enc.write_i64(amount.get());
                    }
                    causafera_domains::ThermalReservoirSchedule::OneShot => enc.write_u8(2),
                }
            });
        }
        out.finish()
    }

    fn mana_root(&self) -> [u8; 32] {
        let mut out = Hashing::new(PhysicalDomain::Mana);
        for (chunk, field) in self.mana.fields() {
            out.write(|enc| {
                encode_chart_chunk(enc, *chunk);
                enc.write_u64(field.intensity().len() as u64);
                for value in field.intensity() {
                    enc.write_i64(*value);
                }
            });
        }
        out.finish()
    }

    fn pattern_root(&self) -> [u8; 32] {
        let mut out = Hashing::new(PhysicalDomain::Patterns);
        out.count(self.pattern_history.len());
        for sample in self.pattern_history.samples() {
            out.write(|enc| {
                encode_chart_chunk(enc, sample.chunk);
                enc.write_u64(sample.pattern.raw());
                enc.write_u8(sample.position.x);
                enc.write_u8(sample.position.y);
                enc.write_u8(sample.position.z);
                enc.write_u64(sample.observed_at.raw());
                enc.write_u64(u64::from(sample.magnitude));
            });
        }
        out.finish()
    }

    fn material_root(&self) -> [u8; 32] {
        let mut out = Hashing::new(PhysicalDomain::Material);
        out.count(self.material_surfaces.len());
        for (id, surface) in &self.material_surfaces {
            out.write(|enc| {
                encode_chart_chunk(enc, id.chunk);
                enc.write_u64(u64::from(id.cell_index));
                enc.write_i64(surface.condition);
                enc.write_u64(surface.contact_count);
                enc.write_u8(u8::from(surface.gate.active));
                enc.write_i64(surface.thermal.retained_energy.get());
            });
        }
        out.finish()
    }

    fn body_root(&self) -> [u8; 32] {
        let mut out = Hashing::new(PhysicalDomain::Bodies);
        out.count(self.actors.len());
        for (id, actor) in &self.actors {
            out.write(|enc| {
                enc.write_u64(id.raw());
                encode_body(enc, actor.body);
                enc.write_u64(actor.sensors.len() as u64);
                for sensor in &actor.sensors {
                    enc.write_u8(sensor.position.x);
                    enc.write_u8(sensor.position.y);
                    enc.write_u8(sensor.position.z);
                    enc.write_u8(sensor.range);
                    enc.write_u64(sensor.kind.raw());
                }
            });
        }
        out.count(self.actor_objects.len());
        for object in self.actor_objects.values() {
            out.write(|enc| {
                enc.write_u64(object.object_key);
                enc.write_i64(object.position.x);
                enc.write_i64(object.position.y);
                enc.write_i64(object.position.z);
                enc.write_i64(object.magnitude);
                enc.write_u8(u8::from(object.accessible));
                enc.write_u8(u8::from(object.occluded));
            });
        }
        out.finish()
    }

    fn population_root(&self) -> [u8; 32] {
        let mut out = Hashing::new(PhysicalDomain::Population);
        out.count(self.population_aggregates.len());
        for (chunk, aggregate) in &self.population_aggregates {
            out.write(|enc| {
                encode_chart_chunk(enc, *chunk);
                enc.write_u64(aggregate.count);
                enc.write_i64(aggregate.material_inflow);
                enc.write_i64(aggregate.material_outflow);
            });
        }
        out.finish()
    }
}

#[cfg(test)]
mod tests;
