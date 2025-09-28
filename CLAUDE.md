# Claude Development Guidelines

## Core Principles

### NO WORKAROUNDS OR ESCAPE HATCHES
- **NEVER** implement workarounds, hacks, or temporary fixes
- **ALWAYS** fix issues properly at their root cause
- If a dependency is missing, add it correctly
- If an API needs introspection, use the proper introspection library
- If something doesn't compile, fix the actual problem, don't comment it out
- No "we'll fix this later" approaches

### Code Quality Standards
1. **Complete Solutions Only**: Every implementation must be production-ready
2. **Proper Dependencies**: Add all required dependencies to Cargo.toml/package.json properly
3. **Type Safety**: Use proper types, never use `any` or unsafe code without explicit justification
4. **Error Handling**: Implement comprehensive error handling, no silent failures
5. **Testing**: Write tests for new functionality

### Project-Specific Requirements

#### Midnight Prover Application
- HTTP server must be fully compatible with proof-server API
- All endpoints must match the exact behavior of the original proof-server
- Transaction review UI must be properly integrated with Tauri events
- System tray functionality must work across all platforms
- Proof generation must use actual midnight-ledger libraries

#### Dependencies
- Always check if a dependency exists in midnight-ledger workspace first
- Use workspace dependencies when available
- For external crates, use the exact version that midnight-ledger uses

#### Architecture
- HTTP server runs on port 6300 by default (same as proof-server)
- Transaction review opens in a separate window
- App continues running in background when main window is closed
- System tray icon provides quick access

## Development Workflow
1. Understand the requirement fully before implementing
2. Check existing code patterns in the codebase
3. Implement the complete solution without shortcuts
4. Test the implementation thoroughly
5. Ensure all dependencies are properly resolved

## Forbidden Practices
- ❌ Commenting out code that doesn't compile
- ❌ Using placeholder implementations
- ❌ Adding TODO comments without immediate resolution
- ❌ Using escape hatches or workarounds
- ❌ Implementing partial solutions
- ❌ Ignoring compilation errors
- ❌ Using mock implementations in production code

## Required Practices
- ✅ Fix all compilation errors properly
- ✅ Add all required dependencies correctly
- ✅ Implement complete, production-ready solutions
- ✅ Follow existing code patterns and conventions
- ✅ Test all functionality before marking as complete
- ✅ Use proper error handling throughout
- ✅ Maintain type safety at all times

## Remember
**If something doesn't work, FIX IT PROPERLY. No exceptions.**