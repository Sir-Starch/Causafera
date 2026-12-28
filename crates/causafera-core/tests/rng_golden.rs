//! Frozen random-stream vectors for the V9 executor and its V10 successor.
//!
//! The expected values were produced by an independent ChaCha12 implementation,
//! not by the code under test: seed packing, word order and the `rand` 0.8
//! sampling algorithms are each written out and compared here. A dependency
//! upgrade that changes any of them fails this target.
//!
//! See `docs/rfc/RFC-PERSIST-003.md`, "Random streams and execution order".

use causafera_core::{Phase, RandomStream, StreamKey};
use causafera_types::SimulationTime;
use rand_chacha::ChaCha12Rng;
use rand_chacha::rand_core::{RngCore, SeedableRng};

const KEY: StreamKey = StreamKey {
    world_seed: 0x0123_4567_89ab_cdef,
    time: SimulationTime::new(0x1122_3344_5566_7788),
    phase: Phase::Mana,
    system_id: 0x99aa_bbcc_ddee_ff00,
};

const SEED: [u8; 32] = [
    0xef, 0xcd, 0xab, 0x89, 0x67, 0x45, 0x23, 0x01, // world_seed, little-endian
    0x88, 0x77, 0x66, 0x55, 0x44, 0x33, 0x22, 0x11, // time, little-endian
    0x04, // phase discriminant
    0x00, 0xff, 0xee, 0xdd, 0xcc, 0xbb, 0xaa, 0x99, // system_id, little-endian
    0, 0, 0, 0, 0, 0, 0,
];

const U64_DRAWS: [u64; 20] = [
    17_209_373_560_585_092_509,
    12_211_454_627_461_090_499,
    11_568_691_703_918_311_079,
    3_915_068_750_320_683_583,
    15_470_722_759_224_694_352,
    13_385_259_109_110_022_773,
    10_570_188_882_341_850_199,
    13_482_645_998_990_477_167,
    17_062_247_634_741_683_917,
    1_299_587_267_900_457_674,
    8_159_833_836_248_519_176,
    17_798_830_033_601_247_860,
    7_599_646_160_435_807_307,
    8_378_316_233_716_005_357,
    18_376_368_864_450_933_056,
    13_968_616_431_223_498_413,
    11_047_788_661_894_945_893,
    685_582_465_079_655_660,
    12_170_814_217_783_581_596,
    2_989_851_634_430_026_333,
];

#[test]
fn the_seed_layout_is_frozen() {
    assert_eq!(KEY.to_seed(), SEED);
}

#[test]
fn a_stream_is_named_chacha12_over_that_seed() {
    let mut stream = RandomStream::from_key(KEY);
    let mut named = ChaCha12Rng::from_seed(SEED);
    for (index, expected) in U64_DRAWS.into_iter().enumerate() {
        assert_eq!(stream.next_u64(), expected, "stream draw {index}");
        assert_eq!(named.next_u64(), expected, "ChaCha12 draw {index}");
    }
}

#[test]
fn float_sampling_is_frozen() {
    let mut stream = RandomStream::from_key(KEY);
    let bits: Vec<u64> = (0..4).map(|_| stream.next_f64().to_bits()).collect();
    assert_eq!(
        bits,
        [
            0x3fed_da7f_425f_b58f,
            0x3fe5_2ef9_a91b_93c9,
            0x3fe4_1187_f9f5_01e6,
            0x3fcb_2a8f_248b_0c64,
        ]
    );
}

#[test]
fn integer_range_sampling_is_frozen() {
    let mut stream = RandomStream::from_key(KEY);
    let unsigned: Vec<u64> = (0..8).map(|_| stream.gen_range(0_u64..1000)).collect();
    assert_eq!(unsigned, [932, 627, 212, 838, 725, 573, 730, 924]);

    let mut stream = RandomStream::from_key(KEY);
    let signed: Vec<i64> = (0..8).map(|_| stream.gen_range(-500_i64..500)).collect();
    assert_eq!(signed, [432, 127, -288, 338, 225, 73, 230, 424]);

    // Just over half the domain, so the rejection branch is exercised.
    let mut stream = RandomStream::from_key(KEY);
    let wide: Vec<u64> = (0..8)
        .map(|_| stream.gen_range(0_u64..(1 << 63) + 1))
        .collect();
    assert_eq!(
        wide,
        [
            8_604_686_780_292_546_255,
            6_105_727_313_730_545_250,
            5_784_345_851_959_155_540,
            6_692_629_554_555_011_387,
            5_285_094_441_170_925_100,
            6_741_322_999_495_238_584,
            8_531_123_817_370_841_959,
            649_793_633_950_228_837,
        ]
    );
}

#[test]
fn shuffle_order_and_consumption_are_frozen() {
    let mut stream = RandomStream::from_key(KEY);
    let mut values: [u8; 16] = std::array::from_fn(|index| index as u8);
    stream.shuffle(&mut values);
    assert_eq!(
        values,
        [4, 9, 5, 3, 2, 7, 6, 15, 12, 14, 0, 8, 13, 11, 1, 10]
    );
    // Where the stream is left matters as much as the permutation.
    assert_eq!(stream.next_u64(), 685_582_465_079_655_660);
}

#[test]
fn seven_phases_execute_in_the_frozen_order() {
    assert_eq!(Phase::COUNT, 7);
    let order: Vec<(Phase, u8)> = Phase::ALL
        .into_iter()
        .map(|phase| (phase, phase.id().0))
        .collect();
    // The discriminant seeds streams; the position is the execution rank. They
    // are deliberately not the same number.
    assert_eq!(
        order,
        [
            (Phase::Physics, 3),
            (Phase::Mana, 4),
            (Phase::Resolution, 5),
            (Phase::Perception, 0),
            (Phase::Cognition, 1),
            (Phase::Action, 2),
            (Phase::Lifecycle, 6),
        ]
    );
}
