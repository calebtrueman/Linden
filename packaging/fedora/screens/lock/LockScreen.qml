// What the locker of Plasma loads. It does nothing itself, so that nothing here can go wrong: if ours does not load,
// that of Plasma takes its place. The simple one that is built into the locker for this case (6.8) cannot be relied
// on: it answers before it has been asked, and then nobody gets in.
import QtQuick

Item {
    id: root

    // The locker looks for these.
    property bool viewVisible: false
    property string notification
    signal clearPassword()
    signal notificationRepeated()

    implicitWidth: 800
    implicitHeight: 600

    onClearPassword: screen.item?.clearPassword()
    onViewVisibleChanged: screen.tell()

    Loader {
        id: screen
        anchors.fill: parent
        focus: true
        function tell() {
            if (item && "viewVisible" in item) item.viewVisible = root.viewVisible;
        }
        source: "Smooth.qml"
        onLoaded: { tell(); screen.forceActiveFocus(); }
        onStatusChanged: {
            const plasma = "file:///usr/share/plasma/shells/org.kde.plasma.desktop/contents/lockscreen/LockScreen.qml";
            if (status === Loader.Error && source.toString() !== plasma) source = plasma;
        }
    }
}
