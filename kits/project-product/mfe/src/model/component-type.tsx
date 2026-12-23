/**
 * What a row of the project's Components tab IS, as a glyph: the product's
 * own, so the kit draws it without the components kit (ADR-0079 Amendment 4:
 * the product and the catalogue require nothing of each other). The words
 * and icons are the catalogue's (the components kit's `componentType`), kept
 * the same so a component looks alike on both screens.
 */

import React from 'react';
import { Cog, Package, Plug, Server, Shapes, type LucideIcon } from 'lucide-react';

/** The types an inventory row can be: a registry entry's kind, or a declared service. */
export type ComponentType = 'gear' | 'plugin' | 'service' | 'kit' | 'other';

/** A registry entry's kind (`gear`, `plugin`, `kit`, `frontx`) as a type; a
 *  FrontX package the registry alone knows is not known to be a screen. */
export function registryComponentType(kind: string | null | undefined): ComponentType {
  return kind === 'gear' || kind === 'plugin' || kind === 'kit' ? kind : 'other';
}

const ICONS: Record<ComponentType, LucideIcon> = {
  gear: Cog,
  plugin: Plug,
  service: Server,
  kit: Package,
  other: Shapes,
};

/** The type's glyph; decorative, so the label beside it says the word. */
export const ComponentTypeIcon: React.FC<{ type: ComponentType; className?: string; size?: number }> = ({
  type,
  className,
  size = 16,
}) => {
  const Icon = ICONS[type] ?? Shapes;
  return (
    <span className={className} data-component-type-icon={type} aria-hidden="true" style={{ display: 'inline-flex', flex: 'none' }}>
      <Icon size={size} />
    </span>
  );
};

ComponentTypeIcon.displayName = 'ComponentTypeIcon';
