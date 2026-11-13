use righttype::deferred_edit::{Context, DeferredEdit, Enqueue, Outcome};

#[test]
fn an_edit_releases_keys_in_order_after_completion() {
    let context = Context {
        window: 1,
        generation: 2,
    };
    let mut edit = DeferredEdit::<_, 3>::new(context, ' ');
    assert_eq!(edit.enqueue(context, 'a'), Enqueue::Held);
    assert_eq!(edit.enqueue(context, 'b'), Enqueue::Held);
    assert_eq!(
        edit.complete(context, Outcome::Applied).collect::<Vec<_>>(),
        ['a', 'b']
    );
}

#[test]
fn failure_replays_the_original_boundary_before_later_keys() {
    let context = Context {
        window: 1,
        generation: 2,
    };
    let mut edit = DeferredEdit::<_, 3>::new(context, ' ');
    assert_eq!(edit.enqueue(context, 'a'), Enqueue::Held);
    assert_eq!(
        edit.complete(context, Outcome::Untouched)
            .collect::<Vec<_>>(),
        [' ', 'a']
    );
}

#[test]
fn stale_focus_cannot_receive_buffered_input() {
    let old = Context {
        window: 1,
        generation: 2,
    };
    let current = Context {
        window: 1,
        generation: 3,
    };
    let mut edit = DeferredEdit::<_, 3>::new(old, ' ');
    assert_eq!(edit.enqueue(old, 'a'), Enqueue::Held);
    assert_eq!(edit.enqueue(current, 'b'), Enqueue::FocusChanged);
    assert!(!edit.is_current(old));
    assert!(!edit.is_current(current));
    assert_eq!(edit.complete(old, Outcome::Untouched).count(), 0);
}

#[test]
fn saturation_is_reported_without_consuming_the_overflowing_key() {
    let context = Context {
        window: 1,
        generation: 2,
    };
    let mut edit = DeferredEdit::<_, 2>::new(context, ' ');
    assert_eq!(edit.enqueue(context, 'a'), Enqueue::Held);
    assert_eq!(edit.enqueue(context, 'b'), Enqueue::Full);
    assert_eq!(
        edit.complete(context, Outcome::Untouched)
            .collect::<Vec<_>>(),
        [' ', 'a']
    );
}

#[test]
fn uncertain_replacement_does_not_duplicate_the_boundary() {
    let context = Context {
        window: 1,
        generation: 2,
    };
    let mut edit = DeferredEdit::<_, 2>::new(context, ' ');
    assert_eq!(edit.enqueue(context, 'a'), Enqueue::Held);
    assert_eq!(
        edit.complete(context, Outcome::Uncertain)
            .collect::<Vec<_>>(),
        ['a']
    );
}

#[test]
fn buffered_modifier_edges_replay_in_their_original_order() {
    let context = Context {
        window: 1,
        generation: 2,
    };
    let mut edit = DeferredEdit::<_, 6>::new(context, (' ', false));
    let chord = [('C', false), ('a', false), ('a', true), ('C', true)];
    for edge in chord {
        assert_eq!(edit.enqueue(context, edge), Enqueue::Held);
    }
    assert_eq!(edit.remaining(), 1);
    assert_eq!(
        edit.complete(context, Outcome::Applied).collect::<Vec<_>>(),
        chord
    );
}

#[test]
fn in_flight_overflow_keeps_press_and_release_order() {
    let context = Context {
        window: 1,
        generation: 2,
    };
    let mut edit = DeferredEdit::<_, 2>::new(context, 0);
    assert_eq!(edit.enqueue(context, 1), Enqueue::Held);
    for edge in 2..=130 {
        assert_eq!(edit.enqueue_in_flight(context, edge), Enqueue::Held);
    }
    assert_eq!(
        edit.complete(context, Outcome::Applied).collect::<Vec<_>>(),
        (1..=130).collect::<Vec<_>>(),
    );
}

#[test]
fn focus_loss_discards_in_flight_overflow() {
    let old = Context {
        window: 1,
        generation: 2,
    };
    let new = Context {
        window: 1,
        generation: 3,
    };
    let mut edit = DeferredEdit::<_, 2>::new(old, 0);
    assert_eq!(edit.enqueue_in_flight(old, 1), Enqueue::Held);
    assert_eq!(edit.enqueue_in_flight(old, 2), Enqueue::Held);
    assert_eq!(edit.enqueue_in_flight(new, 3), Enqueue::FocusChanged);
    assert_eq!(edit.complete(old, Outcome::Untouched).count(), 0);
}
