import Std

-- All fields and parameters range over Int. Only explicit guards constrain calls.
-- Fields, steps and parameters are numbered in declaration order from zero.
namespace ZinProof

structure State where
  x0 : Int
  x1 : Int
  x2 : Int

def initial : State := ⟨(8 : Int), (4 : Int), (12 : Int)⟩

def Invariant (s : State) : Prop :=
  (s.x0 ≥ (0 : Int)) ∧
  (s.x1 ≥ (0 : Int)) ∧
  ((s.x0 + s.x1) = s.x2)

inductive Run : State → State → Prop where
  | start (s : State) : Run s s
  | step0 (o s : State) (p0 : Int) : Run o s → (p0 > (0 : Int)) → (p0 ≤ s.x0) → Run o ⟨(s.x0 - p0), (s.x1 + p0), s.x2⟩
  | step1 (o s : State) (p0 : Int) : Run o s → (p0 > (0 : Int)) → (p0 ≤ s.x1) → Run o ⟨(s.x0 + p0), (s.x1 - p0), s.x2⟩

theorem preserves (o s : State) (h : Run o s) : Invariant o → Invariant s := by
  induction h <;> simp only [Invariant] at * <;> omega

theorem safety (s : State) (h : Run initial s) : Invariant s := by
  apply preserves initial s h
  simp only [Invariant, initial] <;> omega

end ZinProof
#check ZinProof.safety
