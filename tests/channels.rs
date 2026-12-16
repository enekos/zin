use zin::{ErrorKind, audit, parse, verify};

/// A ledger credited by a consumer. `{delivery}`, `{order}` and `{handler}`
/// are filled in by each test.
fn ledger(delivery: &str, order: &str, handler: &str) -> String {
    format!(
        r#"system "Ledger"

type payment is one of p1, p2

state
  paid: set of payment initially set {{}}
  credited: 0..4 initially 0
  seen: set of payment initially set {{}}

channel payments of payment
  holds at most 2
  delivers each message {delivery}
  {order}

define settled as payments is []

always
  settled implies credited is paid.size()

action pay(p: payment)
  only when p not in paid
  paid becomes paid.add(p)
  send p to payments

receive p from payments
{handler}
"#
    )
}

const COUNT: &str = "  credited becomes credited + 1";
const IDEMPOTENT: &str = "  credited becomes if p in seen then credited else credited + 1
  seen becomes seen.add(p)";

fn violation(source: &str) -> String {
    let error = verify(&parse(source).unwrap()).unwrap_err();
    assert_eq!(error.kind, ErrorKind::Violation, "{error}");
    error.to_string()
}

fn passes(source: &str) {
    if let Err(error) = verify(&parse(source).unwrap()) {
        panic!("{error}");
    }
}

fn syntax(source: &str) -> String {
    parse(source).unwrap_err().message
}

#[test]
fn exactly_once_delivery_credits_each_payment_once() {
    passes(&ledger("exactly once", "in any order", COUNT));
}

#[test]
fn a_redelivered_payment_is_credited_twice() {
    let message = violation(&ledger("at least once", "in any order", COUNT));
    assert!(message.contains("redeliver_payments(p"), "{message}");
}

#[test]
fn an_idempotent_handler_survives_redelivery() {
    passes(&ledger("at least once", "in any order", IDEMPOTENT));
}

#[test]
fn a_lost_payment_is_never_credited() {
    let message = violation(&ledger("at most once", "in order", IDEMPOTENT));
    assert!(message.contains("lose_payments(p"), "{message}");
}

#[test]
fn the_generated_actions_follow_the_guarantee() {
    let names = |delivery| {
        let spec = parse(&ledger(delivery, "in order", COUNT)).unwrap();
        spec.actions
            .iter()
            .map(|action| action.name.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(names("exactly once"), ["pay", "deliver_payments"]);
    assert_eq!(
        names("at least once"),
        ["pay", "deliver_payments", "redeliver_payments"]
    );
    assert_eq!(
        names("at most once"),
        ["pay", "deliver_payments", "lose_payments"]
    );
}

const STATUS: &str = r#"system "Status"

type event is one of closed, reopened

state
  account: one of open, closed initially open
  card: one of active, blocked initially active

channel events of event
  holds at most 2
  delivers each message exactly once
  ORDER

always
  events is [] implies (account is open implies card is active)

action close
  only when account is open
  account becomes closed
  send closed to events

action reopen
  only when account is closed
  account becomes open
  send reopened to events

receive e from events
  card becomes if e is closed then blocked else active
"#;

#[test]
fn messages_handled_out_of_order_leave_the_wrong_status() {
    let message = violation(&STATUS.replace("ORDER", "in any order"));
    assert!(
        message.contains("deliver_events(reopened)") && message.contains("deliver_events(closed)"),
        "{message}"
    );
}

#[test]
fn messages_handled_in_order_leave_the_right_status() {
    passes(&STATUS.replace("ORDER", "in order"));
    passes(
        &STATUS
            .replace("ORDER", "in order")
            .replace("exactly once", "at least once"),
    );
}

#[test]
fn a_redelivered_message_is_eventually_acknowledged() {
    let source = ledger("at least once", "in any order", IDEMPOTENT)
        + "\nwhenever payments is not []\n  must reach payments is []\n";
    passes(&source);
}

#[test]
fn a_message_its_handler_refuses_stays_in_flight() {
    let source = ledger(
        "at least once",
        "in any order",
        "  only when credited < 4\n  credited becomes credited + 1",
    ) + "\nwhenever payments is not []\n  must reach payments is []\n";
    let message = violation(&source);
    assert!(message.contains("credited"), "{message}");
}

#[test]
fn a_send_waits_while_its_channel_is_full() {
    let source = r#"system "Full"

type m is one of ping

state
  sent: 0..3 initially 0

channel box of m
  holds at most 2
  delivers each message exactly once

action push
  only when sent < 3
  sent becomes sent + 1
  send ping to box

receive x from box
  sent becomes sent

scenario "The third send waits for a delivery"
  push
  push
  expect box is [ping, ping]
  expect refusal of push
  deliver_box(ping)
  expect box is [ping]
  push
  expect box is [ping, ping] and sent is 3
"#;
    passes(source);
}

#[test]
fn a_handler_can_send_on() {
    let source = r#"system "Relay"

type m is one of job

state
  done: boolean initially false

channel inbox of m
  holds at most 1
  delivers each message at least once

channel outbox of m
  holds at most 2
  delivers each message exactly once

action start
  only when inbox is [] and outbox is [] and not done
  send job to inbox

receive x from inbox
  send x to outbox

receive x from outbox
  done becomes true

scenario "A duplicate relays twice"
  start
  redeliver_inbox(job)
  deliver_inbox(job)
  expect inbox is [] and outbox is [job, job]
  deliver_outbox(job)
  expect done
"#;
    passes(source);
}

#[test]
fn the_audit_leaves_what_a_channel_adds_alone() {
    let spec = parse(&ledger("at least once", "in any order", IDEMPOTENT)).unwrap();
    let report = audit(&spec).unwrap();
    for mutant in &report.mutants {
        assert!(
            !mutant.description.contains("(channel)"),
            "{}",
            mutant.description
        );
    }
}

#[test]
fn channel_declarations_are_checked() {
    let base = ledger("exactly once", "in any order", COUNT);
    let cases = [
        (
            base.replace("  holds at most 2\n", ""),
            "needs 'holds at most <n>'",
        ),
        (
            base.replace("  delivers each message exactly once\n", ""),
            "needs 'delivers each message",
        ),
        (
            base.replace("exactly once", "twice"),
            "write 'delivers each message exactly once'",
        ),
        (
            base.replace("holds at most 2", "holds at most 0"),
            "positive",
        ),
        (
            base.replace("in any order", "sorted"),
            "unknown channel option",
        ),
        (
            base.replace("in any order", "in any order\n  in order"),
            "given twice",
        ),
        (
            base.replace("send p to payments", "send p to refunds"),
            "refunds is not a channel",
        ),
        (
            base.replace("send p to payments", "payments becomes [p]"),
            "payments is a channel",
        ),
        (
            base.replace("receive p from payments", "receive p from refunds"),
            "needs a 'receive <message> from payments' handler",
        ),
        (
            base.clone() + "\nreceive q from payments\n  credited becomes 0\n",
            "already has a receive handler",
        ),
        (
            base.clone() + "\naction deliver_payments\n  credited becomes 0\n",
            "duplicate action deliver_payments",
        ),
        (
            base.replace("  credited: 0..4", "  payments: 0..4"),
            "has the name of a state field",
        ),
        (
            base.replace("send p to payments", "send p"),
            "expected send <message> to <channel>",
        ),
    ];
    for (source, expected) in cases {
        let message = syntax(&source);
        assert!(
            message.contains(expected),
            "{expected:?} not in {message:?}"
        );
    }
}

#[test]
fn a_field_named_send_is_still_assigned() {
    let source = r#"system "Send"

state
  send: 0..1 initially 0

action go
  send becomes 1
"#;
    passes(source);
}

#[test]
fn list_remove_takes_the_first_equal_item_only() {
    let source = r#"system "Remove"

type m is one of a, b

state
  q: list of at most 3 m initially [a, b, a]

action take_a
  only when q is [a, b, a]
  q becomes q.remove(a)

action take_missing
  only when q is [b, a]
  q becomes q.remove(b).remove(b)

scenario "One at a time"
  take_a
  expect q is [b, a]
  take_missing
  expect q is [a]
"#;
    passes(source);
}
