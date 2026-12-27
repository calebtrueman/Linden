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
        color: Qt.rgba(0.07, 0.07, 0.09, 0.6)
        border.color: Qt.rgba(1, 1, 1, 0.13)
        Text { id: words; anchors.centerIn: parent; color: "white"; font.pixelSize: 13; font.weight: Font.Medium; textFormat: Text.PlainText }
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
