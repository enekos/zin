import Std

/- Two pending states, two competing calls, one absorbing goal.
   A maximal run avoiding the goal ends in a refusal of both calls, repeats
   one pending state, or visits both pending states infinitely often. In
   the last case both crossing edges must exist. We can tour all internal
   edges of either recurrent set, satisfying every available promise. -/
namespace Fairness

def step (code state call : Nat) : Nat :=
  code / 4 ^ (2 * state + call) % 4

-- 0 and 1 are pending, 2 is success, 3 is a refusal.
def bad (code left right : Nat) : Bool := Id.run do
  let next := step code
  let edge := fun s t => next s 0 == t || next s 1 == t
  for s in [0, 1] do
    if s == 0 || edge 0 1 then
      if next s 0 == 3 && next s 1 == 3 then return true
      let fair := fun call kind =>
        kind == 0 || next s call == 3 || next s call == s
      if edge s s && fair 0 left && fair 1 right then return true
  let fair := fun call kind =>
    let a := next 0 call
    let b := next 1 call
    kind == 0 || a < 2 || b < 2 ||
      (kind == 1 && (a == 3 || b == 3)) || (a == 3 && b == 3)
  return edge 0 1 && edge 1 0 && fair 0 left && fair 1 right

end Fairness

def main : IO Unit := do
  IO.println "table,passing_schedules"
  for code in [:256] do
    let mut mask := 0
    for i in [:9] do
      unless Fairness.bad code (i % 3) (i / 3) do
        mask := mask + 2 ^ i
    IO.println s!"{code},{mask}"
