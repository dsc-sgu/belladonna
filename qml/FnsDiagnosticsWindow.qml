import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

Window {
    id: window
    title: qsTr("Ошибки детализации ФНС")
    flags: Qt.Dialog | Qt.WindowTitleHint | Qt.WindowCloseButtonHint
    modality: Qt.NonModal
    width: 720
    height: 500
    minimumWidth: 420
    minimumHeight: 300

    property var reports: []
    readonly property var report: reports[reportSelector.currentIndex]

    function showReports(entries) {
        reports = entries
        reportSelector.currentIndex = 0
        show()
        requestActivate()
    }

    Pane {
        anchors.fill: parent

        ColumnLayout {
            anchors.fill: parent
            ComboBox {
                id: reportSelector
                Layout.fillWidth: true
                model: window.reports.map(report => qsTr("Чек %1 · HTTP %2").arg(report.request.key).arg(report.status))
            }
            Label {
                Layout.fillWidth: true
                text: window.report?.reason || ""
                wrapMode: Text.Wrap
            }
            ScrollView {
                Layout.fillWidth: true
                Layout.fillHeight: true
                TextArea {
                    objectName: "fnsDiagnosticText"
                    readOnly: true
                    selectByMouse: true
                    textFormat: TextEdit.PlainText
                    wrapMode: TextEdit.Wrap
                    text: window.report ? qsTr("Запрос") + "\n" + window.report.method + " " + window.report.endpoint
                        + "\n" + JSON.stringify(window.report.request, null, 2)
                        + "\n\n" + qsTr("Ответ · HTTP %1").arg(window.report.status) + "\n" + window.report.response : ""
                }
            }
        }
    }
}
