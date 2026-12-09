// The same plugin under a second name, so one file path can switch off a restricted class that the
// rest of the package keeps banned. oxlint overrides replace a rule's options instead of merging
// them, so without this alias the whole restrict list would be copied into every override.
export { default } from "eslint-plugin-better-tailwindcss";
