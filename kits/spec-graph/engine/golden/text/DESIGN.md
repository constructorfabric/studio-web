# Design

Status: proposed for now

## Cost model

- [ ] `p1` - **ID**: `cpt-cf-billing-component-pricer`

Answers FR-1, FR-1 again and NFR-10; not X-FR-1, FR-1-a or #FR-12a. See ADR-0003.

| Driver | Response |
|---|---|
| `cpt-cf-billing-fr-real-cost` | `cpt-cf-billing-component-pricer`, `cpt-cf-billing-seq-price` |
| FR-1 | `cpt-cf-billing-component-pricer` |
| `cpt-cf-billing-fr-second` twice `cpt-cf-billing-fr-second` | - |

### Algorithm

- [x] `p1` - **ID**: `cpt-cf-billing-algo-price`

1. [x] - `p1` - Read the rate - `inst-read-rate`
2. [ ] - `ph-2` - Multiply - by the count - `inst-multiply`
   - [ X ] - `p1` - Return - `inst-return`
3. [ ] - `p1` - no name

# A second title

1. [ ] - `p1` - A step of nothing - `inst-orphan`

- `cpt-cf-billing-fr-real-cost`
* [`cpt-cf-billing-fr-second`](PRD.md)
