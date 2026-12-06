# Classes

A class bundles named fields with methods. It is a controlled, beginner-friendly
form of object-oriented code: no inheritance, no hidden magic.

```text
class Counter
    field value = 0
    field step = 1

    function inc(self)
        self.value = self.value + self.step
        return self.value
    end

    function describe(self, label)
        return label + ": " + self.value
    end
end

c = Counter()
c.inc()
say(c.describe("count"))   $- count: 1 -$
```

## Rules

- `class Name ... end` declares a class and defines `Name` as a constructor.
  Call it like a function: `Counter()`.
- `field name = default` declares a field. The default is any expression,
  evaluated when the class is defined. Each instance gets its own copy.
- A method is a `function` inside the class. Its **first parameter must be
  `self`**, which refers to the instance. Call it as `c.inc()`; you do not pass
  `self` yourself.
- `self` can only be used inside a method.
- `field` is only special at the start of a line in a class body. It is still a
  normal name everywhere else (`field = 3` works).
- A class cannot declare the same field or method twice, and its body can
  contain only `field` and `function` declarations.
- A method can be stored and called later: `f = c.inc` then `f()` still acts on
  `c`.

## Not included yet

Inheritance, class-level (static) members, and private fields. Classes also run
only on the Rust `em` (VM and `--interpret`); the self-hosted compiler in
`selfhost/` and the C host in `bootstrap-c/` do not support the `class` syntax
or its `MakeClass` opcode (58) yet.
