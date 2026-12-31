---
type: PRD
Status: "Accepted"
owner: 'team: a'
nested:
  status: ignored
---
# Billing — PRD

**Status**: Draft

See [the design](./DESIGN.md#cost-model), [a *nested [x]* label](<../other/a%20b.md> "Title"), ![logo](img/l.png),
[site](https://example.com/a.md), [up](/docs/README.txt#Top), [mail](mailto:a@example.com) and `[code](no.md)`.
By name: [Design][d], [d][] and [missing][zz]. <a id="Custom"></a> <A NAME="second">

[d]: ./DESIGN.md "The design"

## 1. Требования & <b>Goals</b> [link](x.md) ##

#### FR-1: Real cost

- [x] `p1` - **ID**: `cpt-cf-billing-fr-real-cost`

The system computes cost. It needs `cpt-cf-billing-actor-owner` and `cpt-cf-billing-fr-second`.

- [ ] `p2` - `cpt-cf-billing-component-pricer`
- [x] - [`cpt-cf-billing-adr-pricing`](./ADR/0001-pricing.md)

##### Detail

Inside the block of FR-1.

#### FR-2 Second

`p2` - **ID**: `cpt-cf-billing-fr-second`

#### FR-2 Again the same label

**ID**: `cpt-cf-billing-fr-third`

#### **NFR-10** — Fast

* [ ] **ID**: `cpt-cf-billing-nfr-fast`

#### FR-7x not a label

**ID**: `cpt-cf-billing-fr-seventh`
**ID**: [`cpt-cf-billing-fr-linked`](./other.md)

```md
# Not a heading
**ID**: `cpt-cf-billing-fr-in-code`
FR-1 in code
```

~~~
## A tilde fence hides headings, and only from the headings
`cpt-cf-billing-fr-in-tildes`
~~~

## Goals
## Goals
## Goals
### Trailing `code` and snake_case, émigré! 100%
