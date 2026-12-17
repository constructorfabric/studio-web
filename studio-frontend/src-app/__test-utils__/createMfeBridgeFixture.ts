// The host bridge test double lives in the shell SDK, where a kit's tests
// take it from too (`@constructor-studio/shell-sdk/testing`).
export {
  createMfeBridgeFixture,
  mfeContextValue,
  type CreateMfeBridgeFixtureOptions,
  type MfeBridgeFixture,
} from '@constructor-studio/shell-sdk/testing';
