import QtQuick
import QtQuick.Controls

Dialog {
    id: dialog
    anchors.centerIn: parent
    modal: true
    focus: true
    closePolicy: Popup.CloseOnEscape
    padding: 18

    background: Rectangle {
        implicitWidth: 320
        radius: 8
        color: dialog.palette.window
        border.width: 1
        border.color: dialog.palette.mid
    }

    header: Label {
        visible: dialog.title.length > 0
        text: dialog.title
        leftPadding: dialog.padding
        rightPadding: dialog.padding
        topPadding: 14
        bottomPadding: 4
        font.bold: true
        font.pointSize: dialog.font.pointSize > 0 ? dialog.font.pointSize * 1.15 : 12
        elide: Text.ElideRight
    }
}
