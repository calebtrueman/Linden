// What the lock screen and the login screen have in common: the wallpaper, a clock, and a pill that grows into the
// place for the password. It knows nothing of who checks it.
import QtQuick
import QtQuick.Effects
import "Words.js" as Words

FocusScope {
    id: face

    /// The first of these that can be read is shown.
    property var pictures: []
    property string name
    property string avatar
    /// Whether the pill has grown. Without anybody there it is small, and the picture is all there is.
    property bool open: false
    property bool busy: false
    /// Whether there is anything to type, or just a button.
    property bool ask: true
    /// The user is not one of those that are known.
    property bool askName: false
    property string unlock: Words.tr("Unlock")
    property string message
    property bool bad: false
    property bool caps: false
    property alias password: secret.text
    property alias userName: who.text
    property list<QtObject> buttons
    property alias extra: more.data
    property color accent: "#7aa2f7"
    readonly property bool plain: GraphicsInfo.api === GraphicsInfo.Software

    signal submit()
    signal dismiss()
    signal stir()

    function wrong() {
        shake.restart();
        secret.text = "";
        ready();
    }
    function ready() {
        reveal.on = false;
        (askName && who.text === "" ? who : ask ? secret : go).forceActiveFocus();
    }
    function turn() {
        // Nothing that cannot be seen may be clicked, and what is not enabled cannot take the keys.
        full.enabled = open;
        if (open) {
            ready();
        } else {
            secret.text = "";
            sleeper.forceActiveFocus();
        }
    }
    onOpenChanged: turn()
    onAskChanged: if (open) ready()
    onAskNameChanged: if (open) ready()
    Component.onCompleted: turn()

    /// Has the keys while the pill is small. The one that wakes it is the first of the password already, unless it
    /// was only to wake it.
    Item {
        id: sleeper
        Keys.onPressed: event => {
            const text = event.text;
            event.accepted = true;
            if (event.key === Qt.Key_Escape) return;
            face.open = true;
            if (face.ask && !face.askName && text.length > 0 && text.charCodeAt(0) > 32 && text.charCodeAt(0) !== 127) secret.text = text;
        }
    }

    FontLoader { id: icons; source: "icons.ttf" }
    /// For what is large. It has the letters of Western Europe only, so anything else stays in the other face.
    FontLoader { id: serif; source: "fraunces-medium.ttf" }
    function display(text) { return /^[\x20-\xff\u2013-\u2026]*$/.test(text) && serif.status === FontLoader.Ready ? serif.name : Qt.application.font.family; }

    component Glyph: Text {
        font.family: icons.name
        font.pixelSize: 16
        color: "white"
        horizontalAlignment: Text.AlignHCenter
        verticalAlignment: Text.AlignVCenter
    }
    component Round: Rectangle {
        id: round
        property string glyph
        property string label
        property bool on: false
        signal clicked()
        implicitWidth: 38
        implicitHeight: 38
        radius: height / 2
        color: Qt.rgba(1, 1, 1, press.pressed ? 0.26 : press.containsMouse || on ? 0.18 : 0.09)
        border.width: activeFocus ? 2 : 0
        border.color: face.accent
        activeFocusOnTab: true
        Accessible.role: Accessible.Button
        Accessible.name: label
        Accessible.onPressAction: clicked()
        Keys.onReturnPressed: clicked()
        Keys.onEnterPressed: clicked()
        Keys.onSpacePressed: clicked()
        Behavior on color { ColorAnimation { duration: 120 } }
        Glyph { anchors.fill: parent; text: round.glyph }
        MouseArea { id: press; anchors.fill: parent; hoverEnabled: true; onClicked: round.clicked() }
        Rectangle {
            visible: press.containsMouse && round.label !== ""
            anchors { horizontalCenter: parent.horizontalCenter; bottom: parent.top; bottomMargin: 8 }
            width: tip.implicitWidth + 20
            height: 26
            radius: 9
            color: "#e6202028"
            Text { id: tip; anchors.centerIn: parent; text: round.label; color: "white"; font.pixelSize: 12; textFormat: Text.PlainText }
        }
    }
    component Field: FocusScope {
        id: field
        property alias text: input.text
        property alias echo: input.echoMode
        property string hint
        property alias still: input.readOnly
        property real room: 0
        signal accepted()
        height: 42
        Rectangle {
            anchors.fill: parent
            radius: 14
            color: Qt.rgba(1, 1, 1, 0.1)
            border.width: input.activeFocus ? 1.5 : 0
            border.color: face.accent
        }
        Accessible.role: Accessible.EditableText
        Accessible.name: hint
        TextInput {
            id: input
            anchors { fill: parent; leftMargin: 14; rightMargin: 14 + field.room }
            focus: true
            activeFocusOnTab: true
            clip: true
            color: "white"
            selectionColor: face.accent
            font.pixelSize: 15
            verticalAlignment: TextInput.AlignVCenter
            passwordCharacter: "•"
            inputMethodHints: Qt.ImhSensitiveData | Qt.ImhNoAutoUppercase | Qt.ImhNoPredictiveText
            cursorVisible: activeFocus && face.open
            onAccepted: field.accepted()
            Keys.priority: Keys.BeforeItem
            Keys.onPressed: event => {
                face.stir();
                if (event.key === Qt.Key_Escape) {
                    face.dismiss();
                    event.accepted = true;
                }
            }
        }
        Text {
            visible: input.text === "" && input.preeditText === ""
            anchors { fill: input }
            text: field.hint
            textFormat: Text.PlainText
            color: Qt.rgba(1, 1, 1, 0.45)
            font.pixelSize: 14
            verticalAlignment: Text.AlignVCenter
        }
    }

    // The picture.
    Image {
        id: back
        property int turn: 0
        anchors.fill: parent
        fillMode: Image.PreserveAspectCrop
        asynchronous: true
        cache: false
        sourceSize: Qt.size(face.width * Screen.devicePixelRatio, 0)
        source: face.pictures.length > turn ? face.pictures[turn] : ""
        onStatusChanged: {
            if (status === Image.Error && turn + 1 < face.pictures.length) turn += 1;
        }
        opacity: status === Image.Ready ? 1 : 0
        Behavior on opacity { NumberAnimation { duration: 250 } }
    }
    /// The same, small: to blur behind the glass, and to look for the accent.
    Image {
        id: thumb
        visible: false
        width: face.width
        height: face.height
        source: back.status === Image.Ready ? back.source : ""
        sourceSize: Qt.size(240, 0)
        fillMode: Image.PreserveAspectCrop
        asynchronous: true
        cache: false
    }
    /// The name of the desktop, by how wide the picture with the accent is.
    readonly property string brand: ["Vellum", "Linden", "Halcyon", "Hearth"][Math.max(1, Math.min(4, tag.implicitWidth)) - 1]
    Image { id: tag; visible: false; source: taste.from; cache: false }
    /// The accent of Smooth, which leaves it as a picture of one colour.
    Canvas {
        id: taste
        readonly property string from: back.status === Image.Ready ? back.source.toString().replace(/\.png$/, ".accent.png") : ""
        width: 1
        height: 1
        opacity: 0
        onFromChanged: if (/\.accent\.png$/.test(from)) loadImage(from)
        onImageLoaded: requestPaint()
        onPaint: {
            if (from === "" || !isImageLoaded(from)) return;
            const c = getContext("2d");
            c.drawImage(from, 0, 0);
            const d = c.getImageData(0, 0, 1, 1).data;
            const q = Qt.rgba(d[0] / 255, d[1] / 255, d[2] / 255, 1);
            // The one of the light look would be too dark here.
            if (d[3] === 255) face.accent = Qt.hsla(Math.max(0, q.hslHue), q.hslSaturation, Math.max(0.64, q.hslLightness), 1);
        }
    }
    Rectangle {
        anchors.fill: parent
        gradient: Gradient {
            GradientStop { position: 0; color: Qt.rgba(0, 0, 0, 0.32) }
            GradientStop { position: 0.5; color: Qt.rgba(0, 0, 0, 0.12) }
            GradientStop { position: 1; color: Qt.rgba(0, 0, 0, 0.34) }
        }
    }
    Rectangle {
        anchors.fill: parent
        color: "black"
        opacity: face.open ? 0.22 : 0
        Behavior on opacity { NumberAnimation { duration: 300 } }
    }

    // The time.
    Timer {
        property date now: new Date()
        id: clock
        interval: 1000
        repeat: true
        running: true
        onTriggered: { const n = new Date(); if (n.getMinutes() !== now.getMinutes() || n.getHours() !== now.getHours()) now = n; }
    }
    Column {
        anchors.horizontalCenter: parent.horizontalCenter
        y: parent.height * (face.open ? 0.13 : 0.17)
        spacing: 2
        Behavior on y { NumberAnimation { duration: 420; easing.type: Easing.OutBack; easing.overshoot: 0.8 } }
        Text {
            anchors.horizontalCenter: parent.horizontalCenter
            text: Qt.locale().toString(clock.now, Qt.locale().timeFormat(Locale.ShortFormat).replace(/\s*(ap|a|t)$/i, ""))
            color: "white"
            font.pixelSize: Math.min(120, face.height * 0.15)
            font.family: face.display(text)
            font.weight: Font.Medium
            style: Text.Raised
            styleColor: Qt.rgba(0, 0, 0, 0.25)
        }
        Text {
            anchors.horizontalCenter: parent.horizontalCenter
            text: Qt.locale().toString(clock.now, Qt.locale().dateFormat(Locale.LongFormat).replace(/[,.]?\s*(de |г\.)?y+\s*(г\.)?/, ""))
            color: Qt.rgba(1, 1, 1, 0.88)
            font.pixelSize: 21
            font.family: face.display(text)
            font.weight: Font.Medium
            style: Text.Raised
            styleColor: Qt.rgba(0, 0, 0, 0.25)
        }
    }

    // The pill.
    Item {
        id: card
        readonly property real room: Math.max(16, (parent.height - full.height) * 0.62)
        width: face.open ? 348 : small.width + 36
        height: face.open ? full.height + 44 : 44
        x: (parent.width - width) / 2 + slip
        y: face.open ? room : parent.height - height - 48
        property real slip: 0
        property real radius: face.open ? 28 : height / 2
        Behavior on width { NumberAnimation { duration: 420; easing.type: Easing.OutBack; easing.overshoot: 1 } }
        Behavior on height { NumberAnimation { duration: 420; easing.type: Easing.OutBack; easing.overshoot: 1 } }
        Behavior on y { NumberAnimation { duration: 420; easing.type: Easing.OutBack; easing.overshoot: 1 } }
        Behavior on radius { NumberAnimation { duration: 260 } }
        SequentialAnimation {
            id: shake
            loops: 2
            NumberAnimation { target: card; property: "slip"; to: 12; duration: 55 }
            NumberAnimation { target: card; property: "slip"; to: -12; duration: 90 }
            NumberAnimation { target: card; property: "slip"; to: 0; duration: 55 }
        }

        Rectangle { id: shape; anchors.fill: parent; radius: card.radius; color: Qt.rgba(0.07, 0.07, 0.09, face.plain ? 0.86 : 0.55) }
        Item {
            id: glass
            visible: !face.plain && thumb.status === Image.Ready
            anchors.fill: parent
            layer.enabled: visible
            layer.effect: MultiEffect { maskEnabled: true; maskSource: mask; maskThresholdMin: 0.5; maskSpreadAtMin: 1 }
            Image {
                x: -card.x
                y: -card.y
                width: face.width
                height: face.height
                source: thumb.source
                sourceSize: Qt.size(240, 0)
                fillMode: Image.PreserveAspectCrop
                asynchronous: true
                cache: false
                layer.enabled: true
                layer.effect: MultiEffect { blurEnabled: true; blur: 1; blurMax: 48; autoPaddingEnabled: false }
            }
            Rectangle { anchors.fill: parent; color: Qt.rgba(0.07, 0.07, 0.09, 0.62) }
        }
        Rectangle { id: mask; anchors.fill: parent; radius: card.radius; visible: false; layer.enabled: true }
        Rectangle { anchors.fill: parent; radius: card.radius; color: "transparent"; border.color: Qt.rgba(1, 1, 1, 0.13) }

        Row {
            id: small
            anchors.centerIn: parent
            spacing: 10
            opacity: face.open ? 0 : 1
            visible: opacity > 0
            Behavior on opacity { NumberAnimation { duration: 140 } }
            Glyph { text: "\uE72E"; color: face.accent; height: 20 }
            Text { text: face.name; textFormat: Text.PlainText; color: "white"; font.pixelSize: 14; font.weight: Font.DemiBold; height: 20; verticalAlignment: Text.AlignVCenter }
        }
        Column {
            id: full
            x: 22
            y: 22
            width: 304
            spacing: 14
            opacity: face.open ? 1 : 0
            Behavior on opacity { NumberAnimation { duration: 200 } }

            Column {
                width: parent.width
                spacing: 10
                Item {
                    width: 72
                    height: 72
                    anchors.horizontalCenter: parent.horizontalCenter
                    Rectangle { id: disc; anchors.fill: parent; radius: 36; color: face.accent; layer.enabled: true }
                    Text {
                        anchors.centerIn: parent
                        visible: photo.status !== Image.Ready
                        text: (face.name || "?").charAt(0).toUpperCase()
                        color: "#14161e"
                        font.pixelSize: 30
                        font.weight: Font.DemiBold
                    }
                    Image {
                        id: photo
                        anchors.fill: parent
                        source: face.avatar
                        sourceSize: Qt.size(144, 144)
                        fillMode: Image.PreserveAspectCrop
                        layer.enabled: !face.plain
                        layer.effect: MultiEffect { maskEnabled: true; maskSource: disc; maskThresholdMin: 0.5; maskSpreadAtMin: 1 }
                    }
                }
                Text {
                    width: parent.width
                    visible: !face.askName
                    text: face.name
                    textFormat: Text.PlainText
                    color: "white"
                    font.pixelSize: 19
                    font.family: face.display(text)
                    font.weight: Font.Medium
                    horizontalAlignment: Text.AlignHCenter
                    elide: Text.ElideRight
                }
            }
            Field {
                id: who
                width: parent.width
                visible: face.askName
                hint: Words.tr("User name")
                onAccepted: secret.forceActiveFocus()
            }
            Item {
                width: parent.width
                height: 42
                Field {
                    id: secret
                    width: parent.width - 50
                    visible: face.ask
                    still: face.busy
                    room: 30
                    hint: Words.tr("Password")
                    echo: reveal.on ? TextInput.Normal : TextInput.Password
                    onAccepted: if (face.open && !face.busy) face.submit()
                    Glyph {
                        id: reveal
                        property bool on: false
                        visible: secret.text !== ""
                        anchors { right: parent.right; rightMargin: 10; verticalCenter: parent.verticalCenter }
                        width: 26
                        height: 26
                        text: "\uED1A"
                        color: on ? face.accent : Qt.rgba(1, 1, 1, 0.6)
                        MouseArea { anchors.fill: parent; onClicked: reveal.on = !reveal.on }
                    }
                }
                Rectangle {
                    id: go
                    anchors.right: parent.right
                    width: face.ask ? 42 : parent.width
                    height: 42
                    radius: 14
                    color: face.accent
                    opacity: tap.pressed ? 0.8 : 1
                    border.width: activeFocus ? 2 : 0
                    border.color: "white"
                    activeFocusOnTab: true
                    Accessible.role: Accessible.Button
                    Accessible.name: face.unlock
                    Accessible.onPressAction: face.submit()
                    Keys.onReturnPressed: face.submit()
                    Keys.onEnterPressed: face.submit()
                    Keys.onSpacePressed: face.submit()
                    Keys.onEscapePressed: face.dismiss()
                    Glyph { anchors.fill: parent; visible: face.ask && !face.busy; text: "\uE76C"; color: "#14161e"; font.pixelSize: 15 }
                    Text { anchors.centerIn: parent; visible: !face.ask; text: face.unlock; color: "#14161e"; font.pixelSize: 14; font.weight: Font.DemiBold }
                    Row {
                        anchors.centerIn: parent
                        visible: face.ask && face.busy
                        spacing: 3
                        Repeater {
                            model: 3
                            Rectangle {
                                required property int index
                                width: 5; height: 5; radius: 2.5; color: "#14161e"
                                SequentialAnimation on opacity {
                                    running: face.busy && face.open
                                    loops: Animation.Infinite
                                    PauseAnimation { duration: index * 140 }
                                    NumberAnimation { to: 0.2; duration: 300 }
                                    NumberAnimation { to: 1; duration: 300 }
                                    PauseAnimation { duration: (2 - index) * 140 }
                                }
                            }
                        }
                    }
                    MouseArea { id: tap; anchors.fill: parent; enabled: !face.busy; onClicked: face.submit() }
                }
            }
            Text {
                width: parent.width
                visible: text !== ""
                text: [face.message, face.caps && face.ask ? Words.tr("Caps Lock is on") : ""].filter(t => t !== "").join("\n")
                textFormat: Text.PlainText
                color: face.bad && face.message !== "" ? "#ff8f8f" : Qt.rgba(1, 1, 1, 0.75)
                font.pixelSize: 13
                horizontalAlignment: Text.AlignHCenter
                wrapMode: Text.Wrap
            }
            Item { id: more; width: parent.width; height: childrenRect.height; visible: height > 0 }
            Row {
                anchors.horizontalCenter: parent.horizontalCenter
                spacing: 10
                Repeater {
                    model: face.buttons
                    Round {
                        required property QtObject modelData
                        visible: modelData.shown
                        glyph: modelData.glyph
                        label: modelData.label
                        onClicked: modelData.act()
                    }
                }
            }
        }
    }

    // What only a computer with Plasma around it can tell. Without it the rest works all the same.
    Loader {
        source: "Status.qml"
        anchors { right: parent.right; bottom: parent.bottom; margins: 22 }
        opacity: face.open ? 1 : 0.75
    }
}
