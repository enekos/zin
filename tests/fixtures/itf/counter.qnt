module counter {
  var n: int
  action init = n' = 9007199254740993
  action step = n' = n + 1
  val safe = n <= 9007199254740993
}
