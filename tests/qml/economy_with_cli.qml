import QtQuick
import QtQuick.Controls
import "qrc:/belladona" as Belladonna

ApplicationWindow {
    id: window
    required property var desktop
    required property var connectionsModel
    required property var expensesModel
    required property string fixture
    readonly property var scenario: JSON.parse(fixture)
    property int step: 0
    width: 900
    height: 630
    visible: true

    Belladonna.EconomyPage {
        id: economy
        desktop: window.desktop
        anchors.fill: parent

        onPendingChanged: {
            if (pending)
                return
            Qt.callLater(window.continueScenario)
        }
    }

    function continueScenario() {
        if (step === 0 && economy.purchaseId === scenario.purchase && economy.paymentId === scenario.payment) {
            step = 1
            economy.openDocument(scenario.document)
            for (const item of scenario.document.items)
                economy.toggleItem(item.id, true)
            economy.linkEvidence()
        } else if (step === 1 && economy.purchase && economy.purchase.evidence.length === 4) {
            step = 2
            economy.previewSettlement("20000")
        } else if (step === 2 && economy.settlementPreview) {
            if (economy.settlementPreview.remaining_payment_minor !== 50000)
                return Qt.exit(2)
            step = 3
            const request = new XMLHttpRequest()
            request.open("GET", scenario.apply_url)
            request.onreadystatechange = function() {
                if (request.readyState !== XMLHttpRequest.DONE)
                    return
                if (request.status !== 200)
                    return Qt.exit(3)
                economy.confirmSettlement()
            }
            request.send()
        } else if (step === 3 && economy.notice && economy.settlementDraft) {
            if (economy.notice !== "Запись изменилась после открытия")
                return Qt.exit(5)
            step = 4
            economy.reload()
        } else if (step === 4 && economy.payment && economy.payment.remaining_minor === 50000) {
            Qt.exit(economy.purchaseId === scenario.purchase && economy.settlementDraft &&
                economy.obligation.remaining_minor === 0 ? 0 : 4)
        }
    }

    Timer {
        running: true
        interval: 8000
        onTriggered: {
            console.error("economy fixture stopped at step", window.step, economy.notice)
            Qt.exit(1)
        }
    }
}
