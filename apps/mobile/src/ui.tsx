import type { ReactNode } from "react";
import { Pressable, StyleSheet, Text, type TextProps } from "react-native";

export const color = {
  back: "#111418",
  raised: "#1b2027",
  line: "#2e3640",
  text: "#e8ebee",
  muted: "#98a3b0",
  accent: "#2f8f83",
  danger: "#c4483b",
  error: "#f2a097",
};

export function Label(props: TextProps & { kind?: "title" | "muted" | "error" }) {
  const { kind, style, ...rest } = props;
  return <Text {...rest} style={[styles.text, kind && styles[kind], style]} />;
}

interface ButtonProps {
  title: string;
  onPress: () => void;
  kind?: "primary" | "danger" | "quiet";
  disabled?: boolean;
  selected?: boolean;
  small?: boolean;
  icon?: ReactNode;
}

export function Button({ title, onPress, kind, disabled, selected, small }: ButtonProps) {
  return (
    <Pressable
      accessibilityRole="button"
      accessibilityLabel={title}
      accessibilityState={{ disabled: disabled ?? false, selected: selected ?? false }}
      disabled={disabled}
      onPress={onPress}
      hitSlop={6}
      style={({ pressed }) => [
        styles.button,
        small && styles.small,
        kind === "primary" && { backgroundColor: color.accent, borderColor: color.accent },
        kind === "danger" && { backgroundColor: color.danger, borderColor: color.danger },
        kind === "quiet" && { backgroundColor: "transparent", borderColor: "transparent" },
        selected && { backgroundColor: color.accent, borderColor: color.accent },
        (pressed || disabled) && { opacity: 0.5 },
      ]}
    >
      <Label kind={kind === "quiet" ? "muted" : undefined}>{title}</Label>
    </Pressable>
  );
}

const styles = StyleSheet.create({
  text: { color: color.text, fontSize: 16 },
  title: { fontSize: 24, fontWeight: "600" },
  muted: { color: color.muted, fontSize: 14 },
  error: { color: color.error },
  button: {
    minHeight: 44,
    paddingHorizontal: 16,
    justifyContent: "center",
    alignItems: "center",
    borderRadius: 8,
    borderWidth: 1,
    borderColor: color.line,
    backgroundColor: color.raised,
  },
  small: { minHeight: 36, paddingHorizontal: 11 },
});
