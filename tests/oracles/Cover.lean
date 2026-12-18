import Std

/- The mathematical obligation checked by safety/1. This lemma is generic
   over step semantics. The Rust front end and evaluator still need tests. -/
namespace Cover

variable {State Call : Type} (initial : State) (step : State → Call → Option State)

inductive Reach (initial : State) (step : State → Call → Option State) : State → Prop where
  | start : Reach initial step initial
  | advance {s t : State} {c : Call} :
      Reach initial step s → step s c = some t → Reach initial step t

theorem safe (cover invariant : State → Prop)
    (base : cover initial)
    (closed : ∀ s c t, cover s → step s c = some t → cover t)
    (valid : ∀ s, cover s → invariant s)
    (s : State) (run : Reach initial step s) : invariant s := by
  apply valid
  induction run with
  | start => exact base
  | advance _ edge ih => exact closed _ _ _ ih edge

end Cover
