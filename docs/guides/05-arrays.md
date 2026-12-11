# Arrays

Arrays are ordered lists. Indexing is zero-based; out-of-range `xs[i]` reads are errors, while the query methods below use softer fallbacks.

```text
xs = [10, 20, 30]
say(xs[0])       $- 10 -$
xs[0] = 11
xs.add(40)       $- append -$
say(xs.length()) $- 4 -$
```

## Mutating methods

| Method | Purpose |
| --- | --- |
| `add(value)`, `push(value)` | Append |
| `remove(value)`, `removeAt(index)` | Remove by value or index |
| `pop()`, `shift()` | Remove from the end or front |
| `unshift(value)`, `insert(index, value)` | Insert at the front or at `index` |
| `clear()` | Empty the array |
| `reverse()`, `sort()` | Reorder in place |
| `swap(i, j)` | Exchange two positions |

## Query and transform methods

| Method | Purpose |
| --- | --- |
| `length()`, `isEmpty()` | Size information |
| `contains(value)`, `indexOf(value)`, `lastIndexOf(value)`, `count(value)` | Searching |
| `first()`, `last()` | Endpoints |
| `slice(start, end)` | Range copy; out-of-range ends are clamped |
| `join(separator)` | Stringify elements with a separator |
| `concat(other)` | Shallow concatenation |
| `copy()` | Shallow copy |
| `unique()` | Remove duplicates |
| `flatten()` | Flatten one or more nested array levels |

## Methods that take a function

These methods call a function for each item. Pass any function value: a named function, a native such as `len` or `toString`, or a bound method such as `counter.inc`. The function may take the item, or the item and its index (`reduce` passes the running total first). The array is not changed; the callback sees a snapshot.

| Method | Result |
| --- | --- |
| `map(f)` | New array of `f(item)` results |
| `filter(f)` | Items for which `f(item)` is truthy |
| `reduce(f)`, `reduce(f, start)` | Folds the items with `f(total, item)`; an empty array needs `start` |
| `find(f)`, `findIndex(f)` | First matching item (or `null`) / its index (or `-1`) |
| `any(f)`, `all(f)` | Whether some / every item matches |
| `each(f)` | Calls `f` for every item; returns `null` |
| `sortBy(f)` | New array sorted by the key `f(item)` (stable; numbers sort numerically) |
| `groupBy(f)` | Object mapping each key `f(item)` (as text) to the items with that key |

```text
function double(x)
    return x * 2
end
function isEven(n)
    return n % 2 == 0
end
function add(a, b)
    return a + b
end

xs = [1, 2, 3, 4]
say(xs.map(double))              $- [2, 4, 6, 8] -$
say(xs.filter(isEven))           $- [2, 4] -$
say(xs.reduce(add, 0))           $- 10 -$
say(["bb", "a"].sortBy(len))     $- ["a", "bb"] -$
```

Errors raised inside the function propagate out of the method and can be caught with `try`. These methods run on the Rust `em` (VM and `--interpret`); the self-hosted VM in `selfhost/` and `bootstrap-c/emrun` do not provide them yet.

## Indices

Indices count elements for arrays and characters for strings. Most query methods return `null` or an empty result for out-of-range positions; `insert()` clamps to the array bounds and `swap()` returns `false` for invalid indices.

Global array builtins complement the methods:

```text
say(range(5))                  $- [0, 1, 2, 3, 4] -$
say(sum([1, 2, 3]))            $- 6 -$
say(sorted([3, 1, 2]))         $- [1, 2, 3] -$
say(reversed([1, 2, 3]))       $- [3, 2, 1] -$
say(zip([1, 2], ["a", "b"]))   $- [[1, "a"], [2, "b"]] -$
```
