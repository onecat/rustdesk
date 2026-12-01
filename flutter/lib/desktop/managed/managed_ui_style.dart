import 'package:flutter/material.dart';

/// Scope the CatDesk presentation to the unlocked management subtree.
class ManagedUiScope extends InheritedWidget {
  const ManagedUiScope({super.key, required super.child});
  static bool active(BuildContext context) =>
      context.dependOnInheritedWidgetOfExactType<ManagedUiScope>() != null;
  @override
  bool updateShouldNotify(ManagedUiScope oldWidget) => false;
}

Color managedSurface(BuildContext context) =>
    Theme.of(context).brightness == Brightness.dark
        ? const Color(0xFF222933) : Colors.white;
Color managedBorder(BuildContext context) =>
    Theme.of(context).brightness == Brightness.dark
        ? const Color(0xFF36404C) : const Color(0xFFDDE4ED);
BoxDecoration managedCardDecoration(BuildContext context) => BoxDecoration(
    color: managedSurface(context), border: Border.all(color: managedBorder(context)),
    borderRadius: BorderRadius.circular(12));

Widget managedEmptyState(BuildContext context, IconData icon,
    String title, String description) {
  final muted = Theme.of(context).colorScheme.onSurface.withOpacity(0.62);
  return Center(child: SingleChildScrollView(
    padding: const EdgeInsets.all(12),
    child: Column(mainAxisSize: MainAxisSize.min, children: [
      Container(width: 44, height: 44, decoration: BoxDecoration(
        color: Theme.of(context).colorScheme.primary.withOpacity(0.08),
        borderRadius: BorderRadius.circular(12)),
        child: Icon(icon, color: muted, size: 24)),
      const SizedBox(height: 8),
      Text(title, textAlign: TextAlign.center,
        style: const TextStyle(fontSize: 14, fontWeight: FontWeight.w600)),
      if (description.isNotEmpty) ...[
        const SizedBox(height: 4),
        Text(description, textAlign: TextAlign.center,
          style: TextStyle(fontSize: 12, color: muted)),
      ],
    ]),
  ));
}

const double managedConnectionControlHeight = 38;

/// Shared form controls for desktop connection, file transfer and terminal.
InputDecoration managedConnectionInputDecoration(BuildContext context, {
  String? hint = '输入设备 ID 或 IP:端口',
}) {
  final dark = Theme.of(context).brightness == Brightness.dark;
  final border = OutlineInputBorder(
    borderRadius: BorderRadius.circular(8),
    borderSide: BorderSide(color: managedBorder(context)),
  );
  return InputDecoration(
    hintText: hint,
    hintStyle: TextStyle(fontSize: 13,
      color: Theme.of(context).colorScheme.onSurface.withOpacity(0.48)),
    filled: true,
    fillColor: dark ? const Color(0xFF1B222B) : const Color(0xFFFAFBFC),
    counterText: '',
    isDense: true,
    contentPadding: const EdgeInsets.symmetric(horizontal: 12, vertical: 8),
    border: border,
    enabledBorder: border,
    focusedBorder: border.copyWith(
      borderSide: BorderSide(color: Theme.of(context).colorScheme.primary)),
  );
}

ButtonStyle managedConnectionButtonStyle(BuildContext context) =>
    FilledButton.styleFrom(
      backgroundColor: const Color(0xFF0878EF),
      foregroundColor: Colors.white,
      minimumSize: const Size(104, managedConnectionControlHeight),
      padding: const EdgeInsets.symmetric(horizontal: 12),
      textStyle: const TextStyle(fontSize: 13, fontWeight: FontWeight.w600),
      shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(8)),
      tapTargetSize: MaterialTapTargetSize.shrinkWrap,
    );
