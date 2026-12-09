import Std

namespace ThreeStates

abbrev State := Fin 3
abbrev Table := State → Option State
abbrev Mask := Fin 8

def member (m : Mask) (s : State) : Bool := m.val.testBit s.val

def Closed (step : Table) (p : State → Bool) : Prop :=
  ∀ s t : State, p s = true → step s = some t → p t = true

instance (step : Table) (p : State → Bool) : Decidable (Closed step p) := by
  unfold Closed
  infer_instance

inductive Reach (step : Table) : State → Prop where
  | start : Reach step 0
  | advance {s t} : Reach step s → step s = some t → Reach step t

/-- All eight masks together represent every predicate on the three states. -/
theorem mask_exists (p : State → Bool) : ∃ m : Mask, member m = p := by
  have covers : ∀ a b c : Bool, ∃ m : Mask,
      member m 0 = a ∧ member m 1 = b ∧ member m 2 = c := by decide
  obtain ⟨m, ha, hb, hc⟩ := covers (p 0) (p 1) (p 2)
  refine ⟨m, funext fun s => ?_⟩
  have cases : ∀ i : State, i = 0 ∨ i = 1 ∨ i = 2 := by decide
  rcases cases s with h | h | h <;> subst s <;> assumption

/-- Compute reachability by intersecting the closed sets containing the initial state. -/
def InAllClosed (step : Table) (s : State) : Prop :=
  ∀ m : Mask, member m 0 = true → Closed step (member m) → member m s = true

instance (step : Table) (s : State) : Decidable (InAllClosed step s) := by
  unfold InAllClosed
  infer_instance

theorem reach_iff_in_all_closed (step : Table) (s : State) :
    Reach step s ↔ InAllClosed step s := by
  constructor
  · intro run m initial closed
    induction run with
    | start => exact initial
    | advance _ edge ih => exact closed _ _ ih edge
  · intro h
    classical
    obtain ⟨m, eq⟩ := mask_exists (fun t => decide (Reach step t))
    have start : member m 0 = true := by simpa [eq] using (Reach.start (step := step))
    have closed : Closed step (member m) := by
      intro a b ha edge
      simpa [eq] using Reach.advance (by simpa [eq] using ha : Reach step a) edge
    simpa [eq] using h m start closed

/-- The base-four digit for a state is its successor, or 3 for a refusal. -/
def decode (code : Nat) (s : State) : Option State :=
  let n := code / 4 ^ s.val % 4
  if h : n < 3 then some ⟨n, h⟩ else none

end ThreeStates

open ThreeStates

def main : IO Unit := do
  IO.println "table,reachable_states,closed_masks"
  for code in [:64] do
    let step := decode code
    let reachable := (List.finRange 3).foldl (fun acc s =>
      if InAllClosed step s then acc + 2 ^ s.val else acc) 0
    let closed := (List.finRange 8).foldl (fun acc m =>
      if Closed step (member m) then acc + 2 ^ m.val else acc) 0
    IO.println s!"{code},{reachable},{closed}"
