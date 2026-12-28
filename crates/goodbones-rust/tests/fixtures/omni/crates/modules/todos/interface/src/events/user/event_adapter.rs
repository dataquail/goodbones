use todos_application::commands::create_todo::command::CreateTodoCommand;

pub fn on_user_created(name: String) -> CreateTodoCommand {
    CreateTodoCommand { title: name }
}
