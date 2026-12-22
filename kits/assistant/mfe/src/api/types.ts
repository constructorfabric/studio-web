/**
 * What the profile's model keys read beside the keys themselves
 * (`@constructor-studio/assistant-shared`'s `ModelKey`).
 */

/**
 * A provider the model proxy is configured with (`GET /studio-llm/v1/providers`).
 * A member's profile key for it is a private credstore secret named `secret_ref`.
 */
export interface ModelProvider {
  name: string;
  secret_ref: string;
  chat_model?: string | null;
}

export interface ModelProviderList {
  items: ModelProvider[];
  total: number;
}

/** A profile key's value, written as the person's own secret: never shown back. */
export interface PrivateSecretWrite {
  value: string;
  sharing: 'private';
}
