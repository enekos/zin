; Block structure follows indentation and is handled by increase_indent_pattern
; in config.toml. An expression may continue across lines inside delimiters.

(_ "(" ")" @end) @indent
(_ "[" "]" @end) @indent
(_ "{" "}" @end) @indent
