// The language of the keyboard, which matters for a password, and the battery.
import QtQuick
import org.kde.plasma.private.battery as Power
import org.kde.plasma.workspace.components as Plasma

Row {
    spacing: 10
    component Chip: Rectangle {
        property alias text: words.text
        width: words.implicitWidth + 26
        height: 32
        radius: 16
        color: Qt.rgba(0.095, 0.082, 0.066, 0.7)
        border.color: Qt.rgba(0.96, 0.94, 0.9, 0.13)
        Text { id: words; anchors.centerIn: parent; color: "#f5efe5"; font.pixelSize: 13; font.weight: Font.Medium; textFormat: Text.PlainText }
    }
    Chip {
        visible: keys.hasMultipleKeyboardLayouts
        text: keys.layoutNames.longName
        Plasma.KeyboardLayoutSwitcher { id: keys; anchors.fill: parent; acceptedButtons: Qt.NoButton }
        MouseArea { anchors.fill: parent; onClicked: keys.keyboardLayout.switchToNextLayout() }
    }
    Power.BatteryControlModel { id: battery }
    Chip {
        visible: battery.hasInternalBatteries
        text: (battery.pluggedIn ? "⚡ " : "") + Qt.locale().toString(battery.percent, "f", 0) + " %"
    }
}
