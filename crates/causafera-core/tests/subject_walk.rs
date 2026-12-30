//! Looking subjects up in one walk answers what looking each one up answers.

use causafera_core::SubjectRegistry;

#[test]
fn a_walk_answers_every_key_as_a_lookup_does() {
    // Every third number is a subject, so there are absent keys between the
    // present ones.
    let registry =
        SubjectRegistry::bootstrap(1, (0..600_u16).step_by(3).map(|n| n.to_be_bytes().to_vec()))
            .unwrap();
    let ascending = (0..610).collect::<Vec<u16>>();
    let repeats = [5, 6, 6, 6, 9, 9, 10, 12, 12];
    // Jumps longer than a walk would step, forwards and back.
    let jumps = [0, 300, 301, 3, 597, 598, 0, 150, 147, 150, 605, 0, 1, 0];
    // Every key in an order that has no runs at all.
    let scattered = (0..600_u32)
        .map(|n| u16::try_from((n * 7919) % 601).unwrap())
        .collect::<Vec<u16>>();
    for keys in [&ascending[..], &repeats, &jumps, &scattered] {
        let mut walk = registry.walk();
        for &key in keys {
            let key = key.to_be_bytes();
            assert_eq!(walk.id(&key), registry.id(&key), "{key:?}");
        }
    }
    // Keys of other lengths sort among them.
    let mut walk = registry.walk();
    for key in [&[][..], &[0], &[0, 3], &[0, 3, 0], &[0, 6], &[9]] {
        assert_eq!(walk.id(key), registry.id(key), "{key:?}");
    }
}
