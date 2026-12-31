# Design of {Gear Name}

See [the PRD](./PRD.md), [a lost one](./LOST.md), [audit](./PRD.md#audit_trail),
[`cpt-cf-pay-fr-refund`](./PRD.md#refunding), [names](#snakecase-names) and [pricing](ADR/0001-price.md).

## Drivers

| Requirement | Response |
|---|---|
| `cpt-cf-pay-fr-notify` | by mail |

- [x] `p1` - `cpt-cf-pay-fr-take`
- [x] `p1` - `cpt-cf-pay-fr-refund`

## snake_case names

- [ ] `p1` - **ID**: `cpt-cf-pay-component-till`

**Realizes**: `cpt-cf-pay-fr-take`

It needs `cpt-cf-pay-fr-nowhere` and `cpt-cf-elsewhere-fr-thing`.
