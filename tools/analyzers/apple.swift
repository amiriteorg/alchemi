// Built with the trusted image's SwiftSyntax. Only parse candidate sources.
import Foundation
import SwiftParser
import SwiftSyntax

struct Signal: Encodable {
    let kind: String
    let line: Int
}

final class Checks: SyntaxVisitor {
    let locations: SourceLocationConverter
    var signals: [Signal] = []

    init(_ tree: SourceFileSyntax) {
        locations = SourceLocationConverter(fileName: "", tree: tree)
        super.init(viewMode: .sourceAccurate)
    }

    private func emit(_ kind: String, at node: some SyntaxProtocol) {
        let line = locations.location(for: node.positionAfterSkippingLeadingTrivia).line
        signals.append(Signal(kind: kind, line: line))
    }

    override func visit(_ clause: CatchClauseSyntax) -> SyntaxVisitorContinueKind {
        if clause.body.statements.isEmpty {
            emit("empty-catch", at: clause)
        }
        return .visitChildren
    }

    override func visit(_ call: FunctionCallExprSyntax) -> SyntaxVisitorContinueKind {
        guard let member = call.calledExpression.as(MemberAccessExprSyntax.self),
              let first = call.arguments.first else { return .visitChildren }
        let method = member.declName.baseName.text
        if method == "requestAccess", first.label?.text == "for",
           member.base?.as(DeclReferenceExprSyntax.self)?.baseName.text == "AVCaptureDevice",
           first.expression.trimmedDescription == ".video" {
            emit("camera-request", at: call)
        }
        if method == "set", call.arguments.count == 2,
           let base = member.base?.as(MemberAccessExprSyntax.self),
           base.declName.baseName.text == "standard",
           base.base?.as(DeclReferenceExprSyntax.self)?.baseName.text == "UserDefaults",
           first.label == nil, call.arguments.last?.label?.text == "forKey" {
            emit("defaults-write", at: call)
            guard !first.expression.is(NilLiteralExprSyntax.self),
                 !first.expression.is(BooleanLiteralExprSyntax.self),
                 let key = call.arguments.last,
                 let literal = key.expression.as(StringLiteralExprSyntax.self),
                 literal.segments.count == 1,
                 let value = literal.segments.first?.as(StringSegmentSyntax.self)?.content.text,
                 ["password", "passphrase", "apikey", "accesstoken", "refreshtoken", "authtoken", "clientsecret"]
                     .contains(value.lowercased().filter { $0 != "_" && $0 != "-" })
            else { return .visitChildren }
            emit("sensitive-default", at: call)
        }
        return .visitChildren
    }

    override func visit(_ expression: SequenceExprSyntax) -> SyntaxVisitorContinueKind {
        // Require a direct URLSessionConfiguration binding in this statement list.
        let parts = Array(expression.elements)
        guard parts.count == 3, parts[1].is(AssignmentExprSyntax.self),
              let member = parts[0].as(MemberAccessExprSyntax.self),
              member.declName.baseName.text == "tlsMinimumSupportedProtocolVersion",
              let receiver = member.base?.as(DeclReferenceExprSyntax.self)?.baseName.text,
              [".TLSv10", ".TLSv11"].contains(parts[2].trimmedDescription),
              let statements = expression.parent?.parent?.as(CodeBlockItemListSyntax.self)
        else { return .visitChildren }
        for item in statements {
            if item.position >= expression.position { break }
            guard let declaration = item.item.as(VariableDeclSyntax.self) else { continue }
            for binding in declaration.bindings where binding.pattern.trimmedDescription == receiver {
                if let initializer = binding.initializer?.value.as(MemberAccessExprSyntax.self),
                   initializer.base?.trimmedDescription == "URLSessionConfiguration",
                   ["default", "ephemeral"].contains(initializer.declName.baseName.text) {
                    emit("legacy-tls", at: expression)
                }
                return .visitChildren
            }
        }
        return .visitChildren
    }
}

enum Invalid: Error { case syntax }

let input = FileHandle.standardInput.readDataToEndOfFile()
let paths = try JSONDecoder().decode([String].self, from: input)
let results = try paths.map { path -> [Signal] in
    let source = try String(contentsOfFile: path, encoding: .utf8)
    let tree = Parser.parse(source: source)
    guard !tree.hasError else { throw Invalid.syntax }
    let checks = Checks(tree)
    checks.walk(tree)
    return checks.signals
}
FileHandle.standardOutput.write(try JSONEncoder().encode(results))
