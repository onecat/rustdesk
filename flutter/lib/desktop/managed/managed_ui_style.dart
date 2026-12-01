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
