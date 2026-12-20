---
name: shopware-cart-review
description: Review Shopware 6 cart collectors, processors, promotions and line-item pricing for repeat calculation, quantity changes, mixed carts and cart merges. Use when behavior depends on the sequence of cart operations.
---

# Compare cart outcomes across calculations

Identify the promised rule and the unit it applies to, such as per item, per unit or per cart. Locate the collector, processor, subscribers and registration priorities. With Shopware sources available, trace where the original cart, calculation cart and collected data are read and written. Use `shopware_references` on the helper that builds an adjustment when available.

Start at the route, form action or event that adds or changes the item. Compare custom route names and line-item types with existing core registrations. For a decorated controller, identify what it changes and whether a supported cart event or processor receives the same inputs. Explain any ordering or response requirement that prevents substitution.

## Follow one item and a control

Choose an eligible product A and an ineligible product B. Record item IDs, referenced products, quantity, price definition, calculated price, tax, discount or surcharge, delivery cost and cart total where relevant. Distinguish a deliberate stacking rule from an accidental duplicate.

Follow a replacement price definition field by field. Compare quantity, tax rules, reference and list prices and any regulation price before and after rebuilding it. A correct total can coexist with lost price metadata. Check whether the calculation uses gross or net inputs in each supported tax state and whether display and checkout use the same rounding context.

Trace the submitted buy-widget payload through the receiving route at the lowest supported version. Compare nested fields and value types with what that route accepts. A processor may be correct yet never receive the item. For persisted values, follow the calculated line item through order conversion to the key the reader uses.

Choose the smallest distinguishing sequence in an authorized disposable shop or an existing test fixture.

| Sequence | What to compare |
| --- | --- |
| Add A, then recalculate twice without changes | Stable line count, adjustment identity and totals. A collector cache hit must still yield the required inputs. |
| Change A from one to three units and back | Compare with a fresh cart at each quantity. Check thresholds and whether a per-cart fee multiplied. |
| Add B, reverse insertion order, then remove A | B keeps its own price and tax. Adjustments requiring A disappear when it leaves. |
| Change a relevant rule, channel or shipping method | Compare eligibility in the displayed offer, calculated cart and checkout summary under the same context. |
| Merge a guest cart into a customer cart containing A | Check the intended stacking key and quantity policy before treating a merged line as wrong. |
| Edit a quantity on an existing test order | Compare the previous quantity with the new one. For allocations such as seats, verify that only the difference is applied and that reverting restores the original state. |
| Edit shipping costs manually, then recalculate | Compare with the core delivery calculator. Check whether a formula replaces an explicit override and whether translated rule inputs survive a language fallback. |
| Return part of a discounted line, then the remainder | Compare each proposed refund with the calculated share including tax and rounding. Reconcile the sum with the paid total. Quantity times a rounded unit price can differ. |

Use the shop's currency, tax and rounding configuration for the expected values. Compare against a control cart with the same context. Stop before placing a real order.

Report the first divergent step, input fixture, expected and observed line-level difference and the responsible code path. If only source is available, provide an assertion for the smallest failing sequence and label it unverified. Repeated processor invocation is normal and alone does not establish duplicate pricing.
