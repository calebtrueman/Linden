// The login screen, as a theme for SDDM.
import QtQuick
import org.kde.plasma.private.keyboardindicator as Indicator
import "Words.js" as Words

Item {
    id: root
    width: 1600
    height: 900

    property int user: userModel.lastIndex >= 0 ? userModel.lastIndex : 0
    property int session: sessionModel.lastIndex >= 0 ? sessionModel.lastIndex : 0
    property bool other: people.count === 0
    readonly property var person: people.count > 0 ? people.objectAt(user) : null

    /// Our own session goes by the name its user has chosen for it.
    function called(name) { return name === "Vellum" ? face.brand : name; }

    Instantiator {
        id: people
        model: userModel
        QtObject {
            required property string name
            required property string realName
            required property string icon
        }
    }
    Instantiator {
        id: sessions
        model: sessionModel
        QtObject { required property string name }
    }
    Indicator.KeyState { id: capsLock; key: Qt.Key_CapsLock }

    Connections {
        target: sddm
        function onLoginFailed() {
            face.busy = false;
            face.wrong();
            face.bad = true;
            face.message = Words.tr("That is not the right password");
        }
        function onInformationMessage(message) { face.bad = false; face.message = message; }
    }

    Face {
        id: face
        anchors.fill: parent
        focus: true
        open: true
        unlock: Words.tr("Sign in")
        name: root.other ? "" : root.person ? root.person.realName || root.person.name : ""
        // Who has no picture gets one from SDDM that is the same for everybody. The letter says more, as on the lock screen.
        avatar: !root.other && root.person && !/\/faces\/\.face\.icon$/.test(root.person.icon) ? root.person.icon : ""
        askName: root.other
        caps: capsLock.locked
        // What the user has in the session, if Smooth could leave it here. Then the one of the system.
        pictures: (root.person && !root.other ? ["file:///var/lib/smooth-login/" + encodeURIComponent(root.person.name) + ".png"] : []).concat([config.background, config.background2])
        onPasswordChanged: if (password !== "") message = ""
        onDismiss: password = ""
        onSubmit: {
            const name = root.other ? userName : root.person.name;
            if (name === "") return ready();
            busy = true;
            message = "";
            sddm.login(name, password, root.session);
        }
        buttons: [
            Button { glyph: "\uE77B"; label: Words.tr("Switch user"); onAct: {
                if (root.other && people.count > 0) { root.other = false; root.user = 0; }
                else if (root.user + 1 < people.count) root.user += 1;
                else root.other = true;
                face.password = "";
                face.message = "";
                face.ready();
            } },
            Button { glyph: "\uE708"; label: Words.tr("Sleep"); shown: sddm.canSuspend; onAct: sddm.suspend() },
            Button { glyph: "\uE777"; label: Words.tr("Restart"); shown: sddm.canReboot; onAct: sddm.reboot() },
            Button { glyph: "\uE7E8"; label: Words.tr("Shut down"); shown: sddm.canPowerOff; onAct: sddm.powerOff() }
        ]
    }
    // Which session.
    Rectangle {
        id: pick
        anchors { left: parent.left; bottom: parent.bottom; margins: 22 }
        width: Math.max(150, now.implicitWidth + 44)
        height: list.visible ? list.height + 32 : 32
        radius: 16
        color: Qt.rgba(0.07, 0.07, 0.09, 0.6)
        border.color: activeFocus ? face.accent : Qt.rgba(1, 1, 1, 0.13)
        activeFocusOnTab: true
        Accessible.role: Accessible.ComboBox
        Accessible.name: Words.tr("Session")
        Keys.onSpacePressed: root.session = (root.session + 1) % Math.max(1, sessions.count)
        Column {
            id: list
            width: parent.width
            visible: false
            topPadding: 6
            Repeater {
                model: sessionModel
                Rectangle {
                    required property int index
                    required property string name
                    x: 6
                    width: pick.width - 12
                    height: 30
                    radius: 10
                    color: Qt.rgba(1, 1, 1, over.containsMouse ? 0.16 : index === root.session ? 0.09 : 0)
                    Text { anchors { left: parent.left; leftMargin: 10; right: parent.right; rightMargin: 6; verticalCenter: parent.verticalCenter } text: root.called(parent.name); textFormat: Text.PlainText; elide: Text.ElideRight; color: "white"; font.pixelSize: 13 }
                    MouseArea { id: over; anchors.fill: parent; hoverEnabled: true; onClicked: { root.session = parent.index; list.visible = false; face.ready(); } }
                }
            }
        }
        Text {
            id: now
            anchors { bottom: parent.bottom; horizontalCenter: parent.horizontalCenter }
            height: 32
            text: sessions.count > root.session && sessions.objectAt(root.session) ? root.called(sessions.objectAt(root.session).name) : ""
            textFormat: Text.PlainText
            color: "white"
            font.pixelSize: 13
            font.weight: Font.Medium
            verticalAlignment: Text.AlignVCenter
        }
        MouseArea { anchors { left: parent.left; right: parent.right; bottom: parent.bottom } height: 32; onClicked: list.visible = !list.visible }
    }
}
