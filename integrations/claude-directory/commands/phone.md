---
name: phone
description: Inspect accessibility trees, debug WebViews, and run explicit QA checks on your own iOS 27+ or Android app with phone-cli
argument-hint: <app QA check, inspection command, or device setup question>
disable-model-invocation: true
---

# phone-cli mobile app QA

Request: $ARGUMENTS

Follow the `phone` skill (`skills/phone/SKILL.md`):

1. Verify `phone` is installed (`phone --version`) and inspect connected test devices (`phone devices` and `phone doctor`). If `phone` is missing, guide the user through `skills/phone/setup.md`.
2. Read the current app screen before any interaction using `phone snapshot -i --json` or `phone screenshot`, and report the accessibility elements, labels, resource IDs, or WebView state you observe.
3. Run only the explicit UI test steps the user requested for their app under test (`phone open`, `phone tap`, `phone type`, `phone press`, `phone scroll`, `phone browser`, `phone record`, `phone live`). Never trigger purchases, billing changes, or actions outside the user's explicit QA request.
4. On `stale_ref`, select the target ref from the fresh snapshot returned in the error instead of replaying earlier steps.
5. Pass `--cloud` with `LUSOR_API_KEY` only when the user explicitly selects a cloud test phone in their Lusor workspace.
