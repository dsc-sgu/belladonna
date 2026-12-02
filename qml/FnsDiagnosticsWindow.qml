import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

Window {
    id: window
    title: qsTr("Диагностика ФНС")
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
                model: window.reports.map(report => report.request?.key
                    ? qsTr("Чек %1 · HTTP %2").arg(report.request.key).arg(report.status)
                    : qsTr("%1 %2 · HTTP %3").arg(report.method).arg(report.endpoint).arg(report.status))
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
                        + (window.report.request ? "\n" + JSON.stringify(window.report.request, null, 2) : "")
                        + "\n\n" + qsTr("Ответ · HTTP %1").arg(window.report.status)
                        + (window.report.response ? "\n" + window.report.response : "") : ""
                }
            }
        }
    }
}
