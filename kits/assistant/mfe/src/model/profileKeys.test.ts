// @vitest-environment node
import { describe, expect, it } from 'vitest';
import { profileKeyChoices } from './profileKeys';

describe('profileKeyChoices', () => {
  it('offers providers without a profile key first, a saved one as a replacement', () => {
    const providers = [
      { name: 'anthropic', secret_ref: 'anthropic-key', chat_model: 'claude-sonnet-5-5' },
      { name: 'openai', secret_ref: 'openai-key' },
      { name: 'token-factory', secret_ref: 'token-factory-key', chat_model: null },
    ];
    const keys = [
      { provider: 'anthropic', scope: 'profile' },
      // A connection of a provider is not a profile key.
      { provider: 'openai', scope: 'personal' },
    ];
    expect(profileKeyChoices(providers, keys)).toEqual([
      { name: 'openai', secret_ref: 'openai-key', saved: false },
      { name: 'token-factory', secret_ref: 'token-factory-key', saved: false },
      { name: 'anthropic', secret_ref: 'anthropic-key', saved: true },
    ]);
    expect(profileKeyChoices([], keys)).toEqual([]);
  });
});
